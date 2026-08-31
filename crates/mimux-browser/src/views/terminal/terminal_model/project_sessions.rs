//! Pure projection of managed-project configuration over available terminal targets.

use mimux_models::{Project, SessionName};

/// Returns the canonical project session followed by available, unclaimed additional slots.
pub(in crate::views::terminal) fn project_session_names(
    project: &Project,
    projects: &[Project],
    available_session_names: &[SessionName],
) -> Vec<SessionName> {
    let [canonical, first, second] = project.mux_session_name().allowed_session_names();
    std::iter::once(canonical)
        .chain([first, second].into_iter().filter(|session_name| {
            available_session_names.contains(session_name)
                && !projects.iter().any(|candidate| {
                    candidate.id() != project.id()
                        && SessionName::from(candidate.mux_session_name().clone()) == *session_name
                })
        }))
        .collect()
}

/// Resolves the managed project that owns a selectable session in the current projection.
pub(in crate::views::terminal) fn project_for_session<'a>(
    projects: &'a [Project],
    available_session_names: &[SessionName],
    session_name: &SessionName,
) -> Option<&'a Project> {
    projects.iter().find(|project| {
        project_session_names(project, projects, available_session_names).contains(session_name)
    })
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        ProjectColor, ProjectId, ProjectMuxSessionName, ProjectName, ProjectPath, ProjectStatus,
    };

    use super::*;

    fn project(id: &str, canonical: &str) -> Project {
        Project::new(
            ProjectId::try_new(id).unwrap(),
            ProjectName::try_new(id).unwrap(),
            ProjectMuxSessionName::try_new(canonical).unwrap(),
            ProjectPath::try_new(format!("/projects/{id}")).unwrap(),
            Some(ProjectColor::default()),
            ProjectStatus::Enabled,
        )
    }

    fn session_name(value: &str) -> SessionName {
        SessionName::try_new(value).unwrap()
    }

    #[test]
    fn another_projects_canonical_session_owns_a_colliding_slot() {
        let projects = [project("MUX", "mux"), project("MXO", "mux-1")];
        let available = [
            session_name("mux"),
            session_name("mux-1"),
            session_name("mux-2"),
        ];

        assert_eq!(
            project_session_names(&projects[0], &projects, &available),
            [session_name("mux"), session_name("mux-2")]
        );
        assert_eq!(
            project_for_session(&projects, &available, &session_name("mux-1"))
                .unwrap()
                .id()
                .as_ref(),
            "MXO"
        );
    }
}
