//! Creates the shown tab's project session once its stream finds the session missing, on the
//! tab's own host, as mimux-gui starts a missing session when its tab opens.

use leptos::{prelude::*, task::spawn_local};
use mimux_client::MimuxClient;
use mimux_models::{
    HostSession, Project, ProjectId, ProjectName, RemoteHostUnavailable, find_project_session_owner,
};
use mimux_wire::{pb::ErrorReason, terminal::TerminalRejection};

use super::{
    api::create_project_terminal_sessions::{
        checkout_missing_host, create_project_terminal_sessions,
    },
    available_terminal_sessions::AvailableTerminalSessionsContext,
    profile_terminal_tabs::ProfileTerminalTabsContext,
    terminal_state::{
        TerminalCreationFailure, TerminalCreationOutcome, TerminalFailure, TerminalSessionsContext,
    },
};
use crate::{
    shared::{error::log_error, grpc::RequestError},
    views::projects::api::query::use_list_projects,
};

/// Creates the session of the tab the workspace `shown` shows, once the tab's stream finds it
/// missing and an active project owns it, then attaches the tab; a failure stays on the tab.
pub(in crate::views::terminal) fn create_missing_project_sessions(shown: Memo<bool>) {
    let terminal_sessions = expect_context::<TerminalSessionsContext>();
    let profile_tabs = expect_context::<ProfileTerminalTabsContext>();
    let available = expect_context::<AvailableTerminalSessionsContext>();
    let client = expect_context::<MimuxClient>();
    let projects = use_list_projects();
    Effect::new(move |_| {
        if !shown.get() {
            return;
        }
        let Some(session) = terminal_sessions.active_terminal.get() else {
            return;
        };
        let Some(generation) = terminal_sessions.sessions.with(|sessions| {
            sessions
                .find(&session)
                .filter(|open| open.awaits_creation())
                .map(|open| open.generation)
        }) else {
            return;
        };
        let saved_project = profile_tabs.project_id_for_session(&session);
        let Some((project_id, project_name)) = projects.with(|catalog| {
            let projects = catalog.as_ref()?.as_ref().ok()?;
            missing_session_project(&session, saved_project.as_ref(), projects)
                .map(|project| (project.id().clone(), project.display_name().clone()))
        }) else {
            return;
        };
        let began = terminal_sessions
            .sessions
            .try_update(|sessions| sessions.begin_creation(&session, generation))
            .unwrap_or(false);
        if !began {
            return;
        }
        let client = client.clone();
        spawn_local(async move {
            let result = create_project_terminal_sessions(
                &client,
                &project_id,
                session.host(),
                std::slice::from_ref(session.name()),
            )
            .await;
            let outcome = creation_outcome(&result, project_name);
            let attach = outcome == TerminalCreationOutcome::Attach;
            terminal_sessions
                .sessions
                .try_update(|sessions| sessions.finish_creation(&session, generation, outcome));
            if attach {
                available.insert_created_session(&session);
                terminal_sessions.retry_terminal(&session);
                return;
            }
            available.refetch();
            if let Err(error) = result {
                log_error("creating a missing project terminal session failed", error);
            }
        });
    });
}

/// The active project among `projects` that owns `session`: its saved tab's, else the one whose
/// session names include it; `None` for a session outside every active project.
fn missing_session_project<'projects>(
    session: &HostSession,
    saved_project: Option<&ProjectId>,
    projects: &'projects [Project],
) -> Option<&'projects Project> {
    let active = projects
        .iter()
        .filter(|project| project.is_active())
        .collect::<Vec<_>>();
    saved_project
        .and_then(|saved| active.iter().find(|project| project.id() == saved))
        .or_else(|| {
            find_project_session_owner(&active, session.name(), |project| {
                project.mux_session_name()
            })
            .map(|(project, _)| project)
        })
        .copied()
}

/// What a creation of `project`'s session answered means for its tab: attach, when the session
/// was created or already runs, else the failure the tab shows, where a host that does not answer
/// reads as its refusal.
fn creation_outcome(
    result: &Result<(), RequestError>,
    project: ProjectName,
) -> TerminalCreationOutcome {
    let Err(error) = result else {
        return TerminalCreationOutcome::Attach;
    };
    if error.has_api_reason(ErrorReason::AlreadyExists) {
        return TerminalCreationOutcome::Attach;
    }
    if let Some(host) = checkout_missing_host(error) {
        return TerminalCreationOutcome::Failed(TerminalFailure::CreationFailed(
            TerminalCreationFailure::CheckoutMissing { project, host },
        ));
    }
    let unavailable = error
        .api_detail()
        .filter(|detail| detail.reason == i32::from(ErrorReason::HostUnavailable))
        .and_then(|detail| detail.host_unavailable.clone())
        .and_then(|unavailable| RemoteHostUnavailable::try_from(unavailable).ok());
    TerminalCreationOutcome::Failed(unavailable.map_or(
        TerminalFailure::CreationFailed(TerminalCreationFailure::Unexplained),
        |unavailable| TerminalFailure::Rejected(TerminalRejection::HostUnavailable(unavailable)),
    ))
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        ProjectColor, ProjectMuxSessionName, ProjectPath, ProjectPauseSelector, ProjectStatus,
        RemoteHost, RemoteHostUnavailableCause, SessionName,
    };
    use mimux_wire::pb::{ErrorDetail, TerminalHostUnavailable};

    use super::*;

    fn project(id: &str, canonical: &str, status: ProjectStatus) -> Project {
        Project::new(
            ProjectId::try_new(id.to_owned()).unwrap(),
            ProjectName::try_new(canonical.to_owned()).unwrap(),
            ProjectMuxSessionName::try_new(canonical.to_owned()).unwrap(),
            ProjectPath::try_new(format!("/projects/{canonical}").into()).unwrap(),
            Some(ProjectColor::default()),
            status,
        )
    }

    fn on_notebook(name: &str) -> HostSession {
        HostSession::remote(
            RemoteHost::try_new("notebook".to_owned()).unwrap(),
            SessionName::try_new(name.to_owned()).unwrap(),
        )
    }

    fn id(value: &str) -> ProjectId {
        ProjectId::try_new(value.to_owned()).unwrap()
    }

    #[test]
    fn only_a_session_an_active_project_owns_is_created() {
        let projects = [
            project("WRK", "work", ProjectStatus::Active),
            project(
                "OLD",
                "old",
                ProjectStatus::Paused {
                    by: ProjectPauseSelector::Id,
                },
            ),
            project("WRB", "workbench", ProjectStatus::Active),
        ];
        let owner = |session: &str, saved: Option<&str>| {
            missing_session_project(&on_notebook(session), saved.map(id).as_ref(), &projects)
                .map(|project| project.id().to_string())
        };
        assert_eq!(owner("work-2", None).as_deref(), Some("WRK"));
        assert_eq!(
            owner("old", None),
            None,
            "a paused project's session stays missing"
        );
        assert_eq!(owner("scratch", None), None);
        assert_eq!(
            owner("work-2", Some("WRB")).as_deref(),
            Some("WRB"),
            "a saved tab names its project"
        );
        assert_eq!(
            owner("old", Some("OLD")),
            None,
            "a saved tab of a paused project creates nothing"
        );
    }

    fn refused(reason: ErrorReason, detail: ErrorDetail) -> Result<(), RequestError> {
        Err(RequestError::Api {
            detail: Box::new(ErrorDetail {
                reason: reason.into(),
                ..detail
            }),
        })
    }

    fn name(value: &str) -> ProjectName {
        ProjectName::try_new(value.to_owned()).unwrap()
    }

    #[test]
    fn a_running_session_attaches_and_each_refusal_reads_as_the_tab_shows_it() {
        let outcome = |result: &Result<(), RequestError>| creation_outcome(result, name("work"));
        assert_eq!(outcome(&Ok(())), TerminalCreationOutcome::Attach);
        assert_eq!(
            outcome(&refused(ErrorReason::AlreadyExists, ErrorDetail::default())),
            TerminalCreationOutcome::Attach
        );
        let unavailable = RemoteHostUnavailable::new(
            RemoteHost::try_new("notebook".to_owned()).unwrap(),
            "timed out".to_owned(),
            RemoteHostUnavailableCause::AsleepOrOff,
            mimux_models::RemoteHostConnection::default(),
        );
        assert_eq!(
            outcome(&refused(
                ErrorReason::HostUnavailable,
                ErrorDetail {
                    host_unavailable: Some(TerminalHostUnavailable::from(unavailable.clone())),
                    ..ErrorDetail::default()
                }
            )),
            TerminalCreationOutcome::Failed(TerminalFailure::Rejected(
                TerminalRejection::HostUnavailable(unavailable)
            ))
        );
        assert_eq!(
            outcome(&refused(
                ErrorReason::ProjectCheckoutMissing,
                ErrorDetail {
                    host: Some("gus".to_owned()),
                    ..ErrorDetail::default()
                }
            )),
            TerminalCreationOutcome::Failed(TerminalFailure::CreationFailed(
                TerminalCreationFailure::CheckoutMissing {
                    project: name("work"),
                    host: RemoteHost::try_new("gus".to_owned()).unwrap(),
                }
            ))
        );
        for failed in [
            refused(ErrorReason::TerminalUnavailable, ErrorDetail::default()),
            refused(ErrorReason::HostUnavailable, ErrorDetail::default()),
            refused(ErrorReason::ProjectCheckoutMissing, ErrorDetail::default()),
            Err(RequestError::Transport),
        ] {
            assert_eq!(
                outcome(&failed),
                TerminalCreationOutcome::Failed(TerminalFailure::CreationFailed(
                    TerminalCreationFailure::Unexplained
                )),
                "{failed:?}"
            );
        }
    }
}
