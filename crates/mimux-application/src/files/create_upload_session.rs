use std::time::Instant;

use mimux_models::files::upload_session::{UploadChunkBytes, UploadSessionId};

use super::{
    upload_file,
    upload_project_file::UploadProjectFileError,
    upload_sessions::{
        self, UploadSessionDestination, UploadSessionOwner, UploadSessionPlan, UploadSessions,
    },
};
use crate::ports::{
    FileSystemErrorKind, FileSystemProbe, UploadStaging, UploadStagingError, app_db::AppDb,
};

#[derive(Debug)]
pub struct CreateUploadSession {
    pub owner: UploadSessionOwner,
    pub plan: UploadSessionPlan,
    pub now: Instant,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CreateUploadSessionOk {
    pub id: UploadSessionId,
    /// The largest chunk an append accepts.
    pub chunk_size_bytes_max: u64,
}

#[derive(Debug, thiserror::Error)]
pub enum CreateUploadSessionError {
    #[error(transparent)]
    Upload(#[from] upload_file::Error),
    #[error(transparent)]
    Project(#[from] UploadProjectFileError),
    #[error("too many uploads are in progress")]
    Exhausted,
    #[error(transparent)]
    Staging(#[from] UploadStagingError),
}

/// Reserves a staged file for an upload whose destination accepts it now, so a client learns
/// of a missing folder or taken name before sending any bytes. Commit checks again.
#[cqrsy::command]
pub async fn execute(
    command: CreateUploadSession,
    sessions: &UploadSessions,
    staging: &impl UploadStaging,
    file_system: &impl FileSystemProbe,
    database: &impl AppDb,
) -> Result<CreateUploadSessionOk, CreateUploadSessionError> {
    let now = command.now;
    sessions.sweep(staging, now);
    match &command.plan.destination {
        UploadSessionDestination::Directory(directory) => {
            let directory = directory.as_path();
            let path = directory.to_string_lossy().into_owned();
            match file_system.metadata(directory) {
                Ok(metadata) if metadata.is_dir => {}
                Ok(_) => return Err(upload_file::Error::NotDirectory { path }.into()),
                Err(error) => {
                    return Err(match error.kind {
                        FileSystemErrorKind::NotFound => upload_file::Error::NotFound { path },
                        FileSystemErrorKind::PermissionDenied => {
                            upload_file::Error::PermissionDenied { path }
                        }
                        FileSystemErrorKind::Unexpected => upload_file::Error::Unexpected {
                            path,
                            message: error.message,
                        },
                    }
                    .into());
                }
            }
            let target = directory.join(command.plan.file_name.as_str());
            if file_system.metadata(&target).is_ok() {
                return Err(upload_file::Error::AlreadyExists {
                    path: target.to_string_lossy().into_owned(),
                }
                .into());
            }
        }
        UploadSessionDestination::Project {
            project_id,
            confirmed_directory,
        } => {
            upload_sessions::current_project(
                project_id.clone(),
                confirmed_directory.as_ref(),
                database,
            )
            .await?;
        }
    }
    let id = staging.create_staged_upload()?;
    let admitted = sessions
        .lock()
        .admit(id.clone(), command.owner, command.plan, now);
    let Ok(evicted) = admitted else {
        upload_sessions::remove_staged_uploads(staging, &[id]);
        return Err(CreateUploadSessionError::Exhausted);
    };
    upload_sessions::remove_staged_uploads(staging, &evicted);
    Ok(CreateUploadSessionOk {
        id,
        chunk_size_bytes_max: UploadChunkBytes::SIZE_BYTES_MAX_U64,
    })
}
