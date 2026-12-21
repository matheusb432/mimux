//! The requests of the card that edits profiles and projects, which the session window's desktop
//! and the quake answer alike, in order, each within a bound: an unanswered request would leave the
//! card waiting. The caller then refreshes its catalog when the answer says it changed.

use std::time::Duration;

use mimux_client::{MimuxClient, RpcError, projects::unacknowledged_project_warnings, request};
use mimux_models::{
    ProfileId, Project, ProjectChanges, ProjectId, ProjectUpdateWarnings,
    profiles::{
        appearance::ProfileAppearance,
        update::{ObservedChange, ProfileUpdate},
    },
    terminal_layout::TerminalLayout,
};
use mimux_wire::pb::{self, ErrorReason};

use super::{client::RpcDesktopClient, task_picker::server_failure};
use crate::window_shell::catalog_editor::{
    CatalogEditorOutcome, CatalogEditorReply, CatalogEditorRequest, CatalogEditorRequestKind, Look,
    ProfileDetailChanges, ProjectLook, TerminalLayoutChoice,
};

/// Bounds one request's calls together, beyond the client's own bound on each.
const REQUEST_DURATION_MAX: Duration = Duration::from_secs(30);

pub(crate) struct CatalogEditorAnswer {
    pub(crate) reply: CatalogEditorReply,
    /// The request changed profiles or projects, or may have.
    pub(crate) catalog_changed: bool,
}

pub(crate) async fn answer(
    client: &RpcDesktopClient,
    request: CatalogEditorRequest,
) -> CatalogEditorAnswer {
    let CatalogEditorRequest { id, kind } = request;
    let catalog_changed = !matches!(
        kind,
        CatalogEditorRequestKind::LoadProject(_)
            | CatalogEditorRequestKind::RefreshProject(_)
            | CatalogEditorRequestKind::LoadProfile(_)
            | CatalogEditorRequestKind::LoadNewProject
    );
    let outcome = match tokio::time::timeout(REQUEST_DURATION_MAX, outcome(client.mimux(), kind))
        .await
    {
        Ok(Ok(outcome)) => outcome,
        Ok(Err(error)) => CatalogEditorOutcome::Failed(failure(&error)),
        Err(_) => CatalogEditorOutcome::Failed("Mimux's server did not answer in time".to_owned()),
    };
    CatalogEditorAnswer {
        reply: CatalogEditorReply { id, outcome },
        catalog_changed,
    }
}

async fn outcome(
    client: &MimuxClient,
    kind: CatalogEditorRequestKind,
) -> Result<CatalogEditorOutcome, RpcError> {
    match kind {
        CatalogEditorRequestKind::LoadProject(id) => {
            match tokio::try_join!(client.get_project(&id), terminal_layouts(client)) {
                Ok((project, layouts)) => Ok(CatalogEditorOutcome::LoadedProject {
                    project: Box::new(project),
                    layouts,
                }),
                Err(error) => gone_project(error),
            }
        }
        CatalogEditorRequestKind::RefreshProject(id) => match client.get_project(&id).await {
            Ok(project) => Ok(CatalogEditorOutcome::ProjectRefreshed(Box::new(project))),
            Err(error) => gone_project(error),
        },
        CatalogEditorRequestKind::LoadProfile(id) => {
            let (profile, layouts) =
                tokio::try_join!(client.get_profile(id), terminal_layouts(client))?;
            Ok(CatalogEditorOutcome::LoadedProfile {
                profile: Box::new(profile),
                layouts,
            })
        }
        CatalogEditorRequestKind::LoadNewProject => Ok(CatalogEditorOutcome::LoadedNewProject {
            layouts: terminal_layouts(client).await?,
        }),
        CatalogEditorRequestKind::SaveProjectLook { project_id, look } => {
            save_project_look(client, &project_id, &look).await
        }
        CatalogEditorRequestKind::SaveProfileLook {
            profile_id,
            look,
            stored_before,
        } => save_profile_look(client, profile_id, look, stored_before).await,
        CatalogEditorRequestKind::SaveProject {
            project_id,
            changes,
            acknowledged,
        } => save_project(client, &project_id, &changes, &acknowledged).await,
        CatalogEditorRequestKind::SaveProfile(changes) => save_profile(client, changes).await,
        CatalogEditorRequestKind::CreateProject {
            project,
            profile_id,
        } => {
            client.create_project(&project, profile_id).await?;
            Ok(CatalogEditorOutcome::ProjectCreated(
                project.mux_session_name,
            ))
        }
        CatalogEditorRequestKind::CreateProfile(name) => Ok(CatalogEditorOutcome::ProfileCreated(
            client.create_profile(&name).await?,
        )),
        CatalogEditorRequestKind::PauseProject(id) => {
            client.pause_project(&id).await?;
            Ok(saved_project(client.get_project(&id).await))
        }
        CatalogEditorRequestKind::ResumeProject(id) => {
            client.resume_project(&id).await?;
            Ok(saved_project(client.get_project(&id).await))
        }
        CatalogEditorRequestKind::DeleteProject(id) => {
            client.delete_project(&id).await?;
            Ok(CatalogEditorOutcome::Deleted)
        }
        CatalogEditorRequestKind::DeleteProfile(id) => {
            client.delete_profile(id).await?;
            replace_active_profile(client).await;
            Ok(CatalogEditorOutcome::Deleted)
        }
    }
}

/// Replaces the parts of the look the user changed, keeping the others as the server has them,
/// since the server takes the whole look without saying what it replaces.
async fn save_project_look(
    client: &MimuxClient,
    project_id: &ProjectId,
    look: &ObservedChange<ProjectLook>,
) -> Result<CatalogEditorOutcome, RpcError> {
    let project = client.get_project(project_id).await?;
    let current = ProjectLook::from(project.appearance());
    let replacement = look.replacement.rebased(&look.observed, &current);
    client
        .set_project_appearance(
            project_id,
            &replacement.appearance(project.configured_color().unwrap_or_default()),
        )
        .await?;
    Ok(CatalogEditorOutcome::ProjectLookSaved(replacement))
}

async fn save_profile_look(
    client: &MimuxClient,
    profile_id: ProfileId,
    look: ObservedChange<ProfileAppearance>,
    stored_before: Option<ProfileAppearance>,
) -> Result<CatalogEditorOutcome, RpcError> {
    match update_profile_look(client, profile_id, look.clone()).await? {
        CatalogEditorOutcome::ProfileLookConflicted(current)
            if let Some(stored_before) = stored_before =>
        {
            let retried = closing_profile_look(&look, stored_before, current);
            update_profile_look(client, profile_id, retried).await
        }
        outcome => Ok(outcome),
    }
}

async fn update_profile_look(
    client: &MimuxClient,
    profile_id: ProfileId,
    look: ObservedChange<ProfileAppearance>,
) -> Result<CatalogEditorOutcome, RpcError> {
    let replacement = look.replacement;
    match client.update_profile_appearance(profile_id, look).await {
        Ok(()) => Ok(CatalogEditorOutcome::ProfileLookSaved(replacement)),
        Err(error) if error.reason() == Some(ErrorReason::ProfileAppearanceConflict) => {
            let profile = client.get_profile(profile_id).await?;
            Ok(CatalogEditorOutcome::ProfileLookConflicted(
                profile.appearance(),
            ))
        }
        Err(error) => Err(error),
    }
}

/// A closing card's last look against the `current` one: whole when the save before it stored
/// nothing, else only the parts changed since that save.
fn closing_profile_look(
    look: &ObservedChange<ProfileAppearance>,
    stored_before: ProfileAppearance,
    current: ProfileAppearance,
) -> ObservedChange<ProfileAppearance> {
    let replacement = if current == stored_before {
        look.replacement
    } else {
        look.replacement.rebased(&look.observed, &current)
    };
    ObservedChange {
        observed: current,
        replacement,
    }
}

/// Tells a project another client deleted apart from one that could not be read.
fn gone_project(error: RpcError) -> Result<CatalogEditorOutcome, RpcError> {
    match error.reason() {
        Some(ErrorReason::ProjectNotFound) => Ok(CatalogEditorOutcome::ProjectGone),
        _ => Err(error),
    }
}

async fn save_project(
    client: &MimuxClient,
    project_id: &ProjectId,
    changes: &ProjectChanges,
    acknowledged: &ProjectUpdateWarnings,
) -> Result<CatalogEditorOutcome, RpcError> {
    match client
        .update_project(project_id, changes, acknowledged)
        .await
    {
        Ok(()) => Ok(saved_project(client.get_project(project_id).await)),
        Err(error) => match error.detail().and_then(unacknowledged_project_warnings) {
            Some(warnings) => Ok(CatalogEditorOutcome::WarningsUnacknowledged(warnings)),
            None => Err(error),
        },
    }
}

fn saved_project(read: Result<Project, RpcError>) -> CatalogEditorOutcome {
    match read {
        Ok(project) => CatalogEditorOutcome::ProjectSaved(Box::new(project)),
        Err(error) => CatalogEditorOutcome::Failed(format!(
            "The project was saved but not read again: {}",
            failure(&error)
        )),
    }
}

/// Saves each changed detail, so one another client changed first leaves the others saved.
async fn save_profile(
    client: &MimuxClient,
    changes: ProfileDetailChanges,
) -> Result<CatalogEditorOutcome, RpcError> {
    let ProfileDetailChanges {
        profile_id,
        name,
        file_filter,
        terminal_layout,
    } = changes;
    let mut failures = Vec::new();
    if let Some(name) = name
        && let Err(error) = client
            .update_profile(&ProfileUpdate::rename(profile_id, name))
            .await
    {
        failures.push(failure(&error));
    }
    if let Some(filter) = file_filter
        && let Err(error) = client.set_profile_file_filter(profile_id, filter).await
    {
        failures.push(failure(&error));
    }
    if let Some(layout) = terminal_layout
        && let Err(error) = client
            .update_profile_terminal_layout(profile_id, layout)
            .await
    {
        failures.push(failure(&error));
    }
    failures.dedup();
    let profile = client.get_profile(profile_id).await?;
    Ok(CatalogEditorOutcome::ProfileSaved {
        profile: Box::new(profile),
        failure: (!failures.is_empty()).then(|| failures.join("; ")),
    })
}

/// Gives the workspace an active profile again after deleting it, as the PWA does: its first
/// profile, or a new one. Windows on the deleted profile move to it.
async fn replace_active_profile(client: &MimuxClient) {
    let replaced = async {
        if client.active_profile().await?.is_none() {
            client.ensure_active_profile().await?;
        }
        Ok::<_, RpcError>(())
    };
    if let Err(error) = replaced.await {
        tracing::warn!(%error, "the deleted active profile was not replaced");
    }
}

async fn terminal_layouts(client: &MimuxClient) -> Result<Vec<TerminalLayoutChoice>, RpcError> {
    client
        .terminal_actions()
        .get_terminal_layouts(request(pb::GetTerminalLayoutsRequest {}))
        .await?
        .into_inner()
        .layouts
        .into_iter()
        .map(|layout| {
            let layout =
                TerminalLayout::try_from(layout).map_err(|_| RpcError::invalid_response())?;
            Ok(TerminalLayoutChoice {
                id: layout.id(),
                title: layout.configuration().title().to_string(),
            })
        })
        .collect()
}

fn failure(error: &RpcError) -> String {
    match error.reason() {
        Some(ErrorReason::ProfileAppearanceInUse) => {
            "another profile took this look first".to_owned()
        }
        Some(ErrorReason::ProfileNameConflict) => {
            "Another client renamed the profile first. Your name stays; save again to replace \
             theirs."
                .to_owned()
        }
        Some(ErrorReason::ProfileLayoutConflict) => {
            "Another client changed the terminal layout first. Your choice stays; save again to \
             replace theirs."
                .to_owned()
        }
        _ => server_failure(error),
    }
}
