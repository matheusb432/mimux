use std::time::Instant;

use mimux_models::{
    ProjectId, ProjectStatus,
    apps::{AppId, AppLink, AppPath, AppSocketPath, LocalApps},
};
use thiserror::Error;

use super::app_starts::AppStarts;
use crate::{
    ports::{AppSocketError, AppStartError, LocalAppSockets, LocalAppStarter, app_db::AppDb},
    projects::project_store::ProjectReadStore as _,
};

#[derive(Debug)]
pub struct MountApp {
    pub app: AppId,
    pub link: AppLink,
    /// The project the app scopes itself to; absent opens it unscoped.
    pub project: Option<ProjectId>,
}

/// An app whose socket accepts, ready for a grant.
#[derive(Debug)]
pub struct MountedApp {
    pub app: AppId,
    pub link: AppLink,
    /// The project's path, normalized as apps compare paths.
    pub project_path: Option<AppPath>,
}

#[derive(Debug, Error)]
pub enum MountAppError {
    #[error("no app `{0}` is configured")]
    AppNotFound(AppId),
    #[error("project not found: {0}")]
    ProjectNotFound(ProjectId),
    #[error("project {0}'s path cannot scope an app")]
    ProjectPathUnusable(ProjectId),
    /// The socket does not answer, and the app has no start command or started too recently
    /// to start again.
    #[error("the app is not running")]
    Stopped,
    #[error("the app did not start")]
    StartFailed(#[source] Option<AppStartError>),
    #[error("the app's socket is unreachable")]
    Unreachable(#[source] AppSocketError),
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Readies an app for a mount: its socket accepts already, or a missing or refusing socket runs
/// its start command, at most one at a time and one a minute per app, while mounts arriving
/// meanwhile wait for that start's outcome. The start runs on a task the starts table owns, so a
/// mount cancelled mid-start leaves it running for the next.
#[cqrsy::command]
pub async fn execute(
    command: MountApp,
    apps: &LocalApps,
    starts: &AppStarts,
    sockets: &impl LocalAppSockets,
    starter: &(impl LocalAppStarter + Clone),
    db: &impl AppDb,
) -> Result<MountedApp, MountAppError> {
    let app = apps
        .get(&command.app)
        .ok_or_else(|| MountAppError::AppNotFound(command.app.clone()))?;
    let project_path = match command.project {
        Some(project_id) => {
            let project = db
                .projects()
                .get(&project_id, db)
                .await?
                .filter(|project| project.status() == ProjectStatus::Active)
                .ok_or_else(|| MountAppError::ProjectNotFound(project_id.clone()))?;
            let path = project
                .path()
                .as_path()
                .to_str()
                .and_then(|path| AppPath::normalize(path).ok())
                .ok_or(MountAppError::ProjectPathUnusable(project_id))?;
            Some(path)
        }
        None => None,
    };
    let mounted = MountedApp {
        app: app.id.clone(),
        link: command.link,
        project_path,
    };
    if socket_answers(sockets, &app.socket).await? {
        return Ok(mounted);
    }
    let Some(start) = &app.start else {
        return Err(MountAppError::Stopped);
    };
    let turn = starts.turn(&app.id).await;
    // A start that ran while this mount waited for its turn may have served the socket.
    if socket_answers(sockets, &app.socket).await? {
        return Ok(mounted);
    }
    let now = Instant::now();
    if let Some(attempt) = turn.last_attempt()
        && attempt.holds_off(now)
    {
        return Err(if attempt.succeeded {
            MountAppError::Stopped
        } else {
            MountAppError::StartFailed(None)
        });
    }
    let (starter, app, start) = (starter.clone(), app.clone(), start.clone());
    let outcome = starts
        .run(turn, now, async move {
            starter.start(&app.id, &start, &app.socket).await
        })
        .await;
    match outcome {
        Some(Ok(())) => Ok(mounted),
        Some(Err(error)) => Err(MountAppError::StartFailed(Some(error))),
        None => Err(MountAppError::StartFailed(None)),
    }
}

/// Whether the socket answers, after which the mount needs no start; only a missing or refusing
/// socket may be started, so any other failure ends the mount.
async fn socket_answers(
    sockets: &impl LocalAppSockets,
    socket: &AppSocketPath,
) -> Result<bool, MountAppError> {
    match sockets.probe(socket).await {
        Ok(()) => Ok(true),
        Err(error) if error.is_stopped() => Ok(false),
        Err(error) => Err(MountAppError::Unreachable(error)),
    }
}
