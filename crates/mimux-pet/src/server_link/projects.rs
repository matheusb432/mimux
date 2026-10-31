//! The server's projects, which name the sessions their session grammar owns, as the server's own
//! rule assigns a session to a project.

use mimux_models::{Project, ProjectName, SessionName, find_project_session_owner};
use mimux_wire::pb;

/// The server's active projects; a paused project owns no session, as when the server starts one.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ProjectCatalog(Vec<Project>);

impl ProjectCatalog {
    pub fn new(projects: impl IntoIterator<Item = Project>) -> Self {
        Self(projects.into_iter().filter(Project::is_active).collect())
    }

    /// Decodes the server's listing, leaving out a project it cannot read.
    pub fn from_listing(projects: Vec<pb::Project>) -> Self {
        Self::new(projects.into_iter().filter_map(|project| {
            let id = project.id.clone();
            Project::try_from(project)
                .inspect_err(|error| eprintln!("ignored the server's project {id:?}: {error}"))
                .ok()
        }))
    }

    /// The name of the project that owns `session`, if any does.
    pub fn project_name(&self, session: &SessionName) -> Option<&ProjectName> {
        find_project_session_owner(&self.0, session, Project::mux_session_name)
            .map(|(project, _)| project.display_name())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
pub(crate) mod tests {
    use mimux_models::{ProjectId, ProjectMuxSessionName, ProjectPath, ProjectStatus};

    use super::*;

    /// A project `id` named `display_name` whose canonical session is `session`.
    pub(crate) fn project(
        id: &str,
        display_name: &str,
        session: &str,
        status: ProjectStatus,
    ) -> Project {
        Project::new(
            ProjectId::try_new(id.to_owned()).unwrap(),
            ProjectName::try_new(display_name.to_owned()).unwrap(),
            ProjectMuxSessionName::try_new(session.to_owned()).unwrap(),
            ProjectPath::try_new(format!("/srv/{session}").into()).unwrap(),
            None,
            status,
        )
    }

    fn session(name: &str) -> SessionName {
        SessionName::try_new(name.to_owned()).unwrap()
    }

    fn named<'a>(catalog: &'a ProjectCatalog, name: &str) -> Option<&'a str> {
        catalog.project_name(&session(name)).map(AsRef::as_ref)
    }

    #[test]
    fn a_session_takes_the_name_of_the_active_project_its_grammar_names() {
        let catalog = ProjectCatalog::new([
            project("ORC", "Orchard", "orchard", ProjectStatus::Active),
            project("ORS", "Orchard spare", "orchard-1", ProjectStatus::Active),
            project("SHED", "Shed", "shed", ProjectStatus::Paused),
        ]);

        assert_eq!(named(&catalog, "orchard"), Some("Orchard"));
        assert_eq!(named(&catalog, "orchard-2"), Some("Orchard"));
        assert_eq!(
            named(&catalog, "orchard-1"),
            Some("Orchard spare"),
            "a canonical name wins over another project's indexed name"
        );
        assert_eq!(named(&catalog, "shed"), None, "a paused project owns none");
        assert_eq!(named(&catalog, "garden"), None);
    }
}
