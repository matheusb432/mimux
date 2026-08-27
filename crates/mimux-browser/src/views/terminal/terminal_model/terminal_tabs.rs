//! Pure terminal-tab grouping and focus selection.

use mimux_models::{ProfileProject, Project, ProjectId, ProjectMuxSessions, SessionName};

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(in crate::views::terminal) struct VisibleTerminalTab {
    pub(in crate::views::terminal) name: SessionName,
    pub(in crate::views::terminal) project_id: Option<ProjectId>,
    pub(in crate::views::terminal) session_names: Vec<SessionName>,
    pub(in crate::views::terminal) activation_name: SessionName,
    pub(in crate::views::terminal) is_open: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::views::terminal) enum TerminalTabDirection {
    Previous,
    Next,
}

impl VisibleTerminalTab {
    #[must_use]
    pub fn contains(&self, session_name: &SessionName) -> bool {
        self.session_names.contains(session_name)
    }
}

/// Builds one tab per profile project followed by ungrouped open sessions.
pub(in crate::views::terminal) fn visible_tabs(
    profile_projects: Option<&[ProfileProject]>,
    projects: &[Project],
    project_sessions: &[ProjectMuxSessions],
    open: &[SessionName],
) -> Vec<VisibleTerminalTab> {
    let Some(profile_projects) = profile_projects else {
        return open.iter().cloned().map(ungrouped_open_tab).collect();
    };

    let mut visible = profile_projects
        .iter()
        .filter_map(|profile_project| {
            let project = projects
                .iter()
                .find(|candidate| candidate.id() == profile_project.id())?;
            let canonical_name = SessionName::from(project.mux_session_name().clone());
            let session_names = project_sessions
                .iter()
                .find(|group| {
                    group.project_id() == project.id()
                        && group.canonical_session_name() == project.mux_session_name()
                })
                .map_or_else(
                    || vec![canonical_name.clone()],
                    |group| group.session_names().to_vec(),
                );
            let activation_name = session_names
                .iter()
                .find(|name| open.contains(name))
                .cloned()
                .unwrap_or_else(|| canonical_name.clone());
            let is_open = session_names.iter().any(|name| open.contains(name));
            Some(VisibleTerminalTab {
                name: canonical_name,
                project_id: Some(project.id().clone()),
                session_names,
                activation_name,
                is_open,
            })
        })
        .collect::<Vec<_>>();

    let ungrouped = open
        .iter()
        .filter(|name| !visible.iter().any(|tab| tab.contains(name)))
        .cloned()
        .map(ungrouped_open_tab)
        .collect::<Vec<_>>();
    visible.extend(ungrouped);
    visible
}

fn ungrouped_open_tab(name: SessionName) -> VisibleTerminalTab {
    VisibleTerminalTab {
        name: name.clone(),
        project_id: None,
        session_names: vec![name.clone()],
        activation_name: name,
        is_open: true,
    }
}

pub(in crate::views::terminal) fn step_open_terminal_project(
    profile_projects: Option<&[ProfileProject]>,
    projects: &[Project],
    project_sessions: &[ProjectMuxSessions],
    open: &[SessionName],
    current: &SessionName,
    direction: TerminalTabDirection,
) -> Option<SessionName> {
    let tabs = visible_tabs(profile_projects, projects, project_sessions, open)
        .into_iter()
        .filter(|tab| tab.is_open)
        .collect::<Vec<_>>();
    if tabs.len() < 2 {
        return None;
    }
    let current_index = tabs.iter().position(|tab| tab.contains(current))?;
    let next_index = match direction {
        TerminalTabDirection::Previous => (current_index + tabs.len() - 1) % tabs.len(),
        TerminalTabDirection::Next => (current_index + 1) % tabs.len(),
    };
    Some(tabs[next_index].activation_name.clone())
}

/// Selects a project-local neighbor without wrapping at either boundary.
pub(in crate::views::terminal) fn step_project_session(
    project_sessions: &[ProjectMuxSessions],
    current: &SessionName,
    direction: TerminalTabDirection,
) -> Option<SessionName> {
    let group = project_sessions
        .iter()
        .find(|group| group.contains(current))?;
    let current_index = group
        .session_names()
        .iter()
        .position(|session_name| session_name == current)?;
    let next_index = match direction {
        TerminalTabDirection::Previous => current_index.checked_sub(1)?,
        TerminalTabDirection::Next => current_index.checked_add(1)?,
    };
    group.session_names().get(next_index).cloned()
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        Project, ProjectAppearance, ProjectColor, ProjectId, ProjectMuxSessionName,
        ProjectMuxSessions, ProjectName,
    };

    use super::*;

    fn name(value: &str) -> SessionName {
        SessionName::try_new(value).unwrap()
    }

    fn names(values: &[&str]) -> Vec<SessionName> {
        values.iter().map(|value| name(value)).collect()
    }

    fn profile_projects(ids: &[&str]) -> Vec<ProfileProject> {
        ids.iter()
            .map(|value| {
                ProfileProject::new(
                    ProjectId::try_new(*value).unwrap(),
                    ProjectAppearance::default(),
                )
            })
            .collect()
    }

    fn tracked_projects(ids: &[&str]) -> Vec<Project> {
        ids.iter()
            .map(|id| tracked_project(id, &id.to_ascii_lowercase()))
            .collect()
    }

    fn tracked_project(id: &str, mux_session_name: &str) -> Project {
        Project::new(
            ProjectId::try_new(id).unwrap(),
            ProjectName::try_new(id).unwrap(),
            ProjectMuxSessionName::try_new(mux_session_name).unwrap(),
            mimux_models::ProjectPath::try_new(format!("/projects/{id}")).unwrap(),
            Some(ProjectColor::default()),
            mimux_models::ProjectStatus::Enabled,
        )
    }

    fn project_sessions(id: &str, canonical: &str, sessions: &[&str]) -> ProjectMuxSessions {
        ProjectMuxSessions::try_new(
            ProjectId::try_new(id).unwrap(),
            ProjectMuxSessionName::try_new(canonical).unwrap(),
            names(sessions),
        )
        .unwrap()
    }

    #[test]
    fn visible_tabs_group_project_local_sessions_under_the_canonical_tab() {
        let tabs = visible_tabs(
            Some(&profile_projects(&["MUX", "LOM"])),
            &[
                tracked_project("MUX", "mux"),
                tracked_project("LOM", "loom"),
            ],
            &[project_sessions("MUX", "mux", &["mux", "mux-1", "mux-2"])],
            &names(&["mux-2", "scratch"]),
        );

        assert_eq!(tabs.len(), 3);
        assert_eq!(tabs[0].name, name("mux"));
        assert_eq!(tabs[0].session_names, names(&["mux", "mux-1", "mux-2"]));
        assert_eq!(tabs[0].activation_name, name("mux-2"));
        assert!(tabs[0].is_open);
        assert_eq!(tabs[1].name, name("loom"));
        assert!(!tabs[1].is_open);
        assert_eq!(tabs[2].name, name("scratch"));
    }

    #[test]
    fn horizontal_steps_move_between_projects_in_profile_order() {
        let profile_projects = profile_projects(&["MUX", "LOM"]);
        let projects = [
            tracked_project("MUX", "mux"),
            tracked_project("LOM", "loom"),
        ];
        let groups = [project_sessions("MUX", "mux", &["mux", "mux-1", "mux-2"])];
        let open = names(&["mux", "mux-1", "loom"]);

        assert_eq!(
            step_open_terminal_project(
                Some(&profile_projects),
                &projects,
                &groups,
                &open,
                &name("mux-1"),
                TerminalTabDirection::Next,
            ),
            Some(name("loom"))
        );
        assert_eq!(
            step_open_terminal_project(
                Some(&profile_projects),
                &projects,
                &groups,
                &open,
                &name("loom"),
                TerminalTabDirection::Next,
            ),
            Some(name("mux"))
        );
    }

    #[test]
    fn vertical_steps_are_bounded_within_one_project() {
        let groups = [project_sessions("MUX", "mux", &["mux", "mux-1", "mux-2"])];

        assert_eq!(
            step_project_session(&groups, &name("mux"), TerminalTabDirection::Next),
            Some(name("mux-1"))
        );
        assert_eq!(
            step_project_session(&groups, &name("mux-1"), TerminalTabDirection::Previous),
            Some(name("mux"))
        );
        assert_eq!(
            step_project_session(&groups, &name("mux"), TerminalTabDirection::Previous),
            None
        );
        assert_eq!(
            step_project_session(&groups, &name("mux-2"), TerminalTabDirection::Next),
            None
        );
    }

    #[test]
    fn visible_tabs_keep_profile_order_and_append_ungrouped_open_sessions() {
        assert_eq!(
            visible_tabs(
                Some(&profile_projects(&["AA", "BB", "CC"])),
                &tracked_projects(&["AA", "BB", "CC"]),
                &[],
                &names(&["scratch", "cc", "aa"]),
            )
            .into_iter()
            .map(|tab| (tab.name, tab.is_open))
            .collect::<Vec<_>>(),
            [
                (name("aa"), true),
                (name("bb"), false),
                (name("cc"), true),
                (name("scratch"), true),
            ]
        );
    }

    #[test]
    fn visible_tabs_without_a_profile_match_open_sessions() {
        assert_eq!(
            visible_tabs(None, &[], &[], &names(&["scratch", "logs"]))
                .into_iter()
                .map(|tab| tab.name)
                .collect::<Vec<_>>(),
            names(&["scratch", "logs"])
        );
    }
}
