//! Pure terminal-tab visibility and focus selection.

use mimux_models::{ProfileProject, Project, SessionName};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::views::terminal) struct VisibleTerminalTab {
    pub(in crate::views::terminal) name: SessionName,
    pub(in crate::views::terminal) is_open: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::views::terminal) enum TerminalTabDirection {
    Previous,
    Next,
}

impl VisibleTerminalTab {
    pub fn open(name: SessionName) -> Self {
        Self {
            name,
            is_open: true,
        }
    }

    pub fn pinned(name: SessionName) -> Self {
        Self {
            name,
            is_open: false,
        }
    }
}

/// Builds visible project tabs in profile order, followed by temporary tabs.
pub(in crate::views::terminal) fn visible_tabs(
    profile_projects: Option<&[ProfileProject]>,
    projects: &[Project],
    open: &[SessionName],
) -> Vec<VisibleTerminalTab> {
    let Some(profile_projects) = profile_projects else {
        return open.iter().cloned().map(VisibleTerminalTab::open).collect();
    };

    let mut visible = profile_projects
        .iter()
        .filter_map(|project| {
            let name = session_name_for_project(project, projects)?;
            if open.contains(&name) {
                Some(VisibleTerminalTab::open(name))
            } else {
                Some(VisibleTerminalTab::pinned(name))
            }
        })
        .collect::<Vec<_>>();

    visible.extend(
        open.iter()
            .filter(|name| !is_profile_project(profile_projects, projects, name))
            .cloned()
            .map(VisibleTerminalTab::open),
    );
    visible
}

/// Selects a neighboring tab with wraparound.
///
/// Returns `None` when the current tab is absent or no alternative exists.
pub(in crate::views::terminal) fn step_session(
    tabs: &[SessionName],
    current: &SessionName,
    direction: TerminalTabDirection,
) -> Option<SessionName> {
    if tabs.len() < 2 {
        return None;
    }
    let current_index = tabs.iter().position(|tab| tab == current)?;
    let tabs_len = tabs.len();
    let next_index = match direction {
        TerminalTabDirection::Previous => (current_index + tabs_len - 1) % tabs_len,
        TerminalTabDirection::Next => (current_index + 1) % tabs_len,
    };
    Some(tabs[next_index].clone())
}

/// Whether `name` belongs to the active profile's project list.
fn is_profile_project(
    profile_projects: &[ProfileProject],
    projects: &[Project],
    name: &SessionName,
) -> bool {
    profile_projects
        .iter()
        .any(|project| project_matches_session(project, projects, name))
}

fn session_name_for_project(project: &ProfileProject, projects: &[Project]) -> Option<SessionName> {
    projects
        .iter()
        .find(|candidate| candidate.id() == project.id())
        .map(|project| project.mux_session_name().clone().into())
}

pub(in crate::views::terminal) fn project_matches_session(
    project: &ProfileProject,
    projects: &[Project],
    name: &SessionName,
) -> bool {
    projects.iter().any(|candidate| {
        candidate.id() == project.id() && candidate.mux_session_name().as_ref() == name.as_ref()
    })
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        Project, ProjectAppearance, ProjectColor, ProjectId, ProjectMuxSessionName, ProjectName,
    };

    use super::*;

    fn name(value: &str) -> SessionName {
        SessionName::try_new(value.to_string()).unwrap()
    }

    fn v(names: &[&str]) -> Vec<SessionName> {
        names.iter().map(|value| name(value)).collect()
    }

    fn profile_projects(names: &[&str]) -> Vec<ProfileProject> {
        names
            .iter()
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
            ProjectColor::default(),
        )
    }

    #[test]
    fn visible_tabs_uses_the_canonical_project_mux_session_name() {
        assert_eq!(
            visible_tabs(
                Some(&profile_projects(&["LOM"])),
                &[tracked_project("LOM", "loom-tools")],
                &[],
            ),
            vec![VisibleTerminalTab::pinned(name("loom-tools"))]
        );
    }

    #[test]
    fn step_session_wraps_and_rejects_missing_or_solitary_sessions() {
        let t = v(&["a", "b", "c"]);

        assert_eq!(
            step_session(&t, &name("a"), TerminalTabDirection::Next),
            Some(name("b"))
        );
        assert_eq!(
            step_session(&t, &name("c"), TerminalTabDirection::Next),
            Some(name("a"))
        );
        assert_eq!(
            step_session(&t, &name("a"), TerminalTabDirection::Previous),
            Some(name("c"))
        );
        assert_eq!(
            step_session(&v(&["a"]), &name("a"), TerminalTabDirection::Next),
            None
        );
        assert_eq!(
            step_session(&t, &name("z"), TerminalTabDirection::Next),
            None
        );
    }

    #[test]
    fn visible_tabs_keeps_profile_order_when_a_middle_tab_is_closed() {
        assert_eq!(
            visible_tabs(
                Some(&profile_projects(&["AA", "BB", "CC"])),
                &tracked_projects(&["AA", "BB", "CC"]),
                &v(&["aa", "cc"]),
            ),
            vec![
                VisibleTerminalTab::open(name("aa")),
                VisibleTerminalTab::pinned(name("bb")),
                VisibleTerminalTab::open(name("cc"))
            ]
        );
    }

    #[test]
    fn visible_tabs_appends_ad_hoc_open_tabs_after_profile_projects() {
        assert_eq!(
            visible_tabs(
                Some(&profile_projects(&["AA", "BB"])),
                &tracked_projects(&["AA", "BB"]),
                &v(&["scratch", "bb", "aa"]),
            ),
            vec![
                VisibleTerminalTab::open(name("aa")),
                VisibleTerminalTab::open(name("bb")),
                VisibleTerminalTab::open(name("scratch"))
            ]
        );
    }

    #[test]
    fn visible_tabs_without_profile_matches_open_tabs() {
        assert_eq!(
            visible_tabs(None, &[], &v(&["scratch", "logs"])),
            vec![
                VisibleTerminalTab::open(name("scratch")),
                VisibleTerminalTab::open(name("logs"))
            ]
        );
    }
}
