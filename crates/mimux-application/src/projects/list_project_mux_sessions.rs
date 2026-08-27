use mimux_models::{Project, ProjectMuxSessions, ProjectMuxSessionsError, SessionName};
use thiserror::Error;

use super::persistence::{self, ProjectPersistenceError};
use crate::ports::{AppDbStore, ProjectMuxClient, ProjectMuxClientError};

pub struct ListProjectMuxSessions;

#[derive(Debug, Error)]
pub enum ListProjectMuxSessionsError {
    #[error(transparent)]
    Persistence(#[from] ProjectPersistenceError),
    #[error(transparent)]
    Inspection(#[from] ProjectMuxClientError),
    #[error(transparent)]
    InvalidProjectSessions(#[from] ProjectMuxSessionsError),
}

/// Inspects the configured multiplexer once and groups live sessions under enabled projects.
#[cqrsy::query]
pub async fn execute(
    _: ListProjectMuxSessions,
    database: &impl AppDbStore,
    multiplexer: &impl ProjectMuxClient,
) -> Result<Vec<ProjectMuxSessions>, ListProjectMuxSessionsError> {
    let projects = persistence::list_enabled_projects(database).await?;
    if projects.is_empty() {
        return Ok(Vec::new());
    }
    let live_session_names = multiplexer.session_names().await?;

    Ok(group_project_mux_sessions(&projects, &live_session_names)?)
}

fn group_project_mux_sessions(
    projects: &[Project],
    live_session_names: &[SessionName],
) -> Result<Vec<ProjectMuxSessions>, ProjectMuxSessionsError> {
    let canonical_session_names = projects
        .iter()
        .map(|project| SessionName::from(project.mux_session_name().clone()))
        .collect::<Vec<_>>();

    projects
        .iter()
        .map(|project| {
            let supported = ProjectMuxSessions::supported_session_names(project.mux_session_name());
            let session_names = supported
                .into_iter()
                .enumerate()
                .filter_map(|(index, name)| {
                    let canonical = index == 0;
                    let live = live_session_names.contains(&name);
                    let collides_with_canonical =
                        !canonical && canonical_session_names.contains(&name);
                    (canonical || live && !collides_with_canonical).then_some(name)
                });
            ProjectMuxSessions::try_new(
                project.id().clone(),
                project.mux_session_name().clone(),
                session_names,
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        ProjectColor, ProjectId, ProjectMuxSessionName, ProjectName, ProjectPath, ProjectStatus,
    };

    use super::*;

    fn project(id: &str, session_name: &str) -> Project {
        Project::new(
            ProjectId::try_new(id).unwrap(),
            ProjectName::try_new(id).unwrap(),
            ProjectMuxSessionName::try_new(session_name).unwrap(),
            ProjectPath::try_new(format!("/projects/{id}")).unwrap(),
            Some(ProjectColor::default()),
            ProjectStatus::Enabled,
        )
    }

    fn live(names: &[&str]) -> Vec<SessionName> {
        names
            .iter()
            .map(|name| SessionName::try_new(*name).unwrap())
            .collect()
    }

    #[test]
    fn groups_live_derived_sessions_and_reserves_other_canonical_names() {
        let groups = group_project_mux_sessions(
            &[project("MUX", "mux"), project("MXO", "mux-1")],
            &live(&["mux", "mux-1", "mux-2"]),
        )
        .unwrap();

        assert_eq!(
            groups[0]
                .session_names()
                .iter()
                .map(AsRef::<str>::as_ref)
                .collect::<Vec<_>>(),
            ["mux", "mux-2"]
        );
        assert_eq!(
            groups[1]
                .session_names()
                .iter()
                .map(AsRef::<str>::as_ref)
                .collect::<Vec<_>>(),
            ["mux-1"]
        );
    }
}
