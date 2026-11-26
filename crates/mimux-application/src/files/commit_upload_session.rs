use std::{mem::DropGuard, path::PathBuf, time::Instant};

use mimux_models::files::upload_session::UploadSessionId;

use super::{
    upload_file,
    upload_project_file::UploadProjectFileError,
    upload_sessions::{self, CommitRefusal, CommitStep, UploadSessionDestination, UploadSessions},
};
use crate::ports::{FileUploadStore, UploadStaging, app_db::AppDb};

#[derive(Clone, Debug)]
pub struct CommitUploadSession {
    pub id: UploadSessionId,
    pub now: Instant,
}

#[derive(Debug, thiserror::Error)]
pub enum CommitUploadSessionError {
    #[error("the upload session was not found")]
    NotFound,
    #[error("the upload session is busy")]
    Busy,
    #[error("the upload has {staged_bytes} of its {size_bytes} bytes")]
    Incomplete { staged_bytes: u64, size_bytes: u64 },
    #[error(transparent)]
    Upload(#[from] upload_file::Error),
    #[error(transparent)]
    Project(#[from] UploadProjectFileError),
}

/// Moves a fully staged upload into its destination with the rules of an ordinary upload: a
/// directory upload never replaces a file, and a project upload checks the project again and
/// numbers a taken name. Returns the stored path, again for a commit retried after success.
#[cqrsy::command]
pub async fn execute(
    command: CommitUploadSession,
    sessions: &UploadSessions,
    staging: &impl UploadStaging,
    store: &impl FileUploadStore,
    database: &impl AppDb,
) -> Result<PathBuf, CommitUploadSessionError> {
    let CommitUploadSession { id, now } = command;
    sessions.sweep(staging, now);
    let step = sessions
        .lock()
        .begin_commit(&id, now)
        .map_err(|refusal| match refusal {
            CommitRefusal::NotFound => CommitUploadSessionError::NotFound,
            CommitRefusal::Busy => CommitUploadSessionError::Busy,
            CommitRefusal::Incomplete {
                staged_bytes,
                size_bytes,
            } => CommitUploadSessionError::Incomplete {
                staged_bytes,
                size_bytes,
            },
        })?;
    let plan = match step {
        CommitStep::Committed(path) => return Ok(path),
        CommitStep::Publish(plan) => plan,
    };
    let committing = sessions.abandon_commit_on_drop(&id, now);
    let size_bytes = plan.size.bytes();
    let stored = match &plan.destination {
        UploadSessionDestination::Directory(directory) => staging
            .publish_staged_upload_new(&id, size_bytes, directory.as_path(), &plan.file_name)
            .map_err(|error| upload_file::store_error(error).into()),
        UploadSessionDestination::Project {
            project_id,
            confirmed_directory,
        } => async {
            let project = upload_sessions::current_project(
                project_id.clone(),
                confirmed_directory.as_ref(),
                database,
            )
            .await?;
            let directory = store
                .prepare_project_directory(project.path(), project.upload_directory())
                .map_err(upload_file::store_error)?;
            staging
                .publish_staged_upload_unique(&id, size_bytes, &directory, &plan.file_name)
                .map_err(|error| UploadProjectFileError::from(upload_file::store_error(error)))
        }
        .await
        .map_err(Into::into),
    };
    DropGuard::dismiss(committing);
    sessions
        .lock()
        .finish_commit(&id, stored.as_ref().ok().cloned(), now);
    stored
}
