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
                        && candidate.mux_session_name().as_ref() == session_name.as_ref()
                })
        }))
        .collect()
}

/// Resolves the managed project that owns a selectable session in the current projection.
pub(crate) fn project_for_session<'a>(
    projects: &'a [Project],
    available_session_names: &[SessionName],
    session_name: &SessionName,
) -> Option<&'a Project> {
    projects
        .iter()
        .find(|project| project.mux_session_name().as_ref() == session_name.as_ref())
        .or_else(|| {
            if !available_session_names.contains(session_name) {
                return None;
            }
            projects
                .iter()
                .find(|project| project.mux_session_name().owns_session(session_name))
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
            ProjectId::try_new(id.to_owned()).unwrap(),
            ProjectName::try_new(id.to_owned()).unwrap(),
            ProjectMuxSessionName::try_new(canonical.to_owned()).unwrap(),
            ProjectPath::try_new(format!("/projects/{id}").into()).unwrap(),
            Some(ProjectColor::default()),
            ProjectStatus::Active,
        )
    }

    fn session_name(value: &str) -> SessionName {
        SessionName::try_new(value.to_owned()).unwrap()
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

    #[test]
    fn only_additional_sessions_require_availability_when_resolving_a_project() {
        let projects = [project("MUX", "mux"), project("MXO", "mux-1")];
        for (name, available, expected) in [
            ("mux", false, Some("MUX")),
            ("mux-1", false, Some("MXO")),
            ("mux-1", true, Some("MXO")),
            ("mux-2", false, None),
            ("mux-2", true, Some("MUX")),
            ("mux-1-1", true, Some("MXO")),
            ("mux-3", true, None),
            ("unmanaged", true, None),
        ] {
            let name = session_name(name);
            let available = if available {
                vec![name.clone()]
            } else {
                Vec::new()
            };
            assert_eq!(
                project_for_session(&projects, &available, &name)
                    .map(|project| project.id().as_ref()),
                expected,
                "session {name}",
            );
        }
    }
}
