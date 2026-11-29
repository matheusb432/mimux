//! Creates the shown tab's project session once its stream finds the session missing, on the
//! tab's own host, as mimux-gui starts a missing session when its tab opens.

use leptos::{prelude::*, task::spawn_local};
use mimux_client::MimuxClient;
use mimux_models::{
    HostSession, Project, ProjectId, RemoteHostUnavailable, find_project_session_owner,
};
use mimux_wire::{pb::ErrorReason, terminal::TerminalRejection};

use super::{
    api::create_project_terminal_sessions::create_project_terminal_sessions,
    available_terminal_sessions::AvailableTerminalSessionsContext,
    profile_terminal_tabs::ProfileTerminalTabsContext,
    terminal_state::{TerminalFailure, TerminalSessionsContext},
};
use crate::{
    shared::{error::log_error, grpc::RequestError},
    views::projects::api::query::use_list_projects,
};

/// Creates the session of the tab the workspace `shown` shows, once the tab's stream finds it
/// missing and a project owns it, then attaches the tab; a failure stays on the tab.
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
        let Some(project_id) = projects.with(|catalog| {
            let listed = catalog
                .as_ref()
                .and_then(|catalog| catalog.as_ref().ok())
                .map(Vec::as_slice);
            missing_session_project(&session, saved_project, listed)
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
            let outcome = creation_outcome(&result);
            let attach = outcome.is_ok();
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

/// The project that owns `session`: its saved tab's, else the active project among `projects`
/// whose session names include it; `None` for a session outside every project and, without a
/// saved tab, while the projects load.
fn missing_session_project(
    session: &HostSession,
    saved_project: Option<ProjectId>,
    projects: Option<&[Project]>,
) -> Option<ProjectId> {
    if saved_project.is_some() {
        return saved_project;
    }
    let active = projects?
        .iter()
        .filter(|project| project.is_active())
        .collect::<Vec<_>>();
    find_project_session_owner(&active, session.name(), |project| {
        project.mux_session_name()
    })
    .map(|(project, _)| project.id().clone())
}

/// What a creation's answer means for its tab: attach, when the session was created or already
/// runs, else the failure the tab shows, where a host that does not answer reads as its refusal.
fn creation_outcome(result: &Result<(), RequestError>) -> Result<(), TerminalFailure> {
    let Err(error) = result else {
        return Ok(());
    };
    if error.has_api_reason(ErrorReason::AlreadyExists) {
        return Ok(());
    }
    let unavailable = error
        .api_detail()
        .filter(|detail| detail.reason == i32::from(ErrorReason::HostUnavailable))
        .and_then(|detail| detail.host_unavailable.clone())
        .and_then(|unavailable| RemoteHostUnavailable::try_from(unavailable).ok());
    Err(
        unavailable.map_or(TerminalFailure::CreationFailed, |unavailable| {
            TerminalFailure::Rejected(TerminalRejection::HostUnavailable(unavailable))
        }),
    )
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        ProjectColor, ProjectMuxSessionName, ProjectName, ProjectPath, ProjectStatus, RemoteHost,
        RemoteHostUnavailableCause, SessionName,
    };
    use mimux_wire::pb::{ErrorDetail, TerminalHostUnavailable};

    use super::*;

    fn project(id: &str, status: ProjectStatus) -> Project {
        Project::new(
            ProjectId::try_new(id.to_owned()).unwrap(),
            ProjectName::try_new(id.to_owned()).unwrap(),
            ProjectMuxSessionName::try_new(id.to_lowercase()).unwrap(),
            ProjectPath::try_new(format!("/projects/{id}").into()).unwrap(),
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
            project("WRK", ProjectStatus::Active),
            project(
                "OLD",
                ProjectStatus::Paused {
                    by: mimux_models::ProjectPauseSelector::Id,
                },
            ),
        ];
        assert_eq!(
            missing_session_project(&on_notebook("wrk-2"), None, Some(&projects)),
            Some(id("WRK"))
        );
        assert_eq!(
            missing_session_project(&on_notebook("old"), None, Some(&projects)),
            None,
            "a paused project's session is left missing"
        );
        assert_eq!(
            missing_session_project(&on_notebook("scratch"), None, Some(&projects)),
            None
        );
        assert_eq!(
            missing_session_project(&on_notebook("wrk"), None, None),
            None,
            "without a saved tab, the session waits for the projects to load"
        );
        assert_eq!(
            missing_session_project(&on_notebook("wrk"), Some(id("WRK")), None),
            Some(id("WRK")),
            "a saved tab names its project before the projects load"
        );
    }

    fn refused(
        reason: ErrorReason,
        host_unavailable: Option<TerminalHostUnavailable>,
    ) -> Result<(), RequestError> {
        Err(RequestError::Api {
            detail: Box::new(ErrorDetail {
                reason: reason.into(),
                host_unavailable,
                ..ErrorDetail::default()
            }),
        })
    }

    #[test]
    fn a_session_that_already_runs_attaches_and_an_unanswering_host_reads_as_its_refusal() {
        assert_eq!(creation_outcome(&Ok(())), Ok(()));
        assert_eq!(
            creation_outcome(&refused(ErrorReason::AlreadyExists, None)),
            Ok(())
        );
        let unavailable = RemoteHostUnavailable::new(
            RemoteHost::try_new("notebook".to_owned()).unwrap(),
            "timed out".to_owned(),
            RemoteHostUnavailableCause::AsleepOrOff,
            mimux_models::RemoteHostConnection::default(),
        );
        assert_eq!(
            creation_outcome(&refused(
                ErrorReason::HostUnavailable,
                Some(TerminalHostUnavailable::from(unavailable.clone()))
            )),
            Err(TerminalFailure::Rejected(
                TerminalRejection::HostUnavailable(unavailable)
            ))
        );
        for failed in [
            refused(ErrorReason::TerminalUnavailable, None),
            refused(ErrorReason::HostUnavailable, None),
            Err(RequestError::Transport),
        ] {
            assert_eq!(
                creation_outcome(&failed),
                Err(TerminalFailure::CreationFailed),
                "{failed:?}"
            );
        }
    }
}
