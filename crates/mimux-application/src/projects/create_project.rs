use anyhow::Context as _;
use mimux_models::{NewProject, ProfileId};
use thiserror::Error;

use crate::{
    ports::app_db::{AppDb, AppDbTransaction},
    profiles::profile_project_store::ProfileProjectStore as _,
    projects::project_store::{ProjectWriteError, ProjectWriteStore},
};

#[derive(Debug)]
pub struct CreateProject {
    pub profile_id: Option<ProfileId>,
    pub project: NewProject,
}

#[derive(Debug, Error)]
pub enum CreateProjectError {
    #[error("profile not found: {0}")]
    ProfileNotFound(ProfileId),
    #[error("profile project limit reached")]
    ProfileProjectLimitReached,
    #[error("project identity or metadata already exists")]
    AlreadyExists,
    #[error("selected terminal layout was not found")]
    TerminalLayoutNotFound,
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Creates an active project without mutating multiplexer state.
#[cqrsy::command]
pub async fn execute(command: CreateProject, db: &impl AppDb) -> Result<(), CreateProjectError> {
    let mut tx = db
        .begin_write()
        .await
        .context("starting project creation")?;
    if let Some(profile) = command.profile_id {
        let count = db
            .profiles()
            .project_count(profile, &mut tx)
            .await?
            .ok_or(CreateProjectError::ProfileNotFound(profile))?;
        if crate::profiles::profile_project_limit_reached_after_addition(true, count + 1) {
            return Err(CreateProjectError::ProfileProjectLimitReached);
        }
    }
    db.projects()
        .insert(&command.project, &mut tx)
        .await
        .map_err(|error| match error {
            ProjectWriteError::Conflict => CreateProjectError::AlreadyExists,
            ProjectWriteError::TerminalLayoutNotFound => CreateProjectError::TerminalLayoutNotFound,
            ProjectWriteError::Unexpected(error) => CreateProjectError::Unexpected(error),
        })?;
    if let Some(profile) = command.profile_id {
        db.profiles()
            .append_project(profile, &command.project.id, &mut tx)
            .await?;
    }
    tx.commit().await.context("committing project creation")?;
    Ok(())
}
