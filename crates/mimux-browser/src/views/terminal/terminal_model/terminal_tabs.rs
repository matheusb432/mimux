//! Pure terminal-tab grouping and browser-local focus selection.

use std::collections::HashMap;

use mimux_models::{ProfileProject, ProfileTerminalTabs, Project, ProjectId, SessionName};

use super::project_sessions::{project_for_session, project_session_names};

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

pub(in crate::views::terminal) fn cycle_tab_session(
    tab: &VisibleTerminalTab,
    active: Option<&SessionName>,
) -> SessionName {
    active
        .and_then(|active| tab.session_names.iter().position(|name| name == active))
        .and_then(|index| {
            tab.session_names
                .get(index + 1)
                .or(tab.session_names.first())
        })
        .unwrap_or(&tab.activation_name)
        .clone()
}

pub(in crate::views::terminal) fn replacement_after_deletion(
    tabs: &[VisibleTerminalTab],
    deleted: &SessionName,
    open: &[SessionName],
) -> Option<SessionName> {
    let remaining = |name: &&SessionName| *name != deleted && open.contains(name);
    let Some(index) = tabs.iter().position(|tab| tab.contains(deleted)) else {
        return open.iter().find(remaining).cloned();
    };
    tabs[index]
        .session_names
        .iter()
        .find(remaining)
        .cloned()
        .or_else(|| {
            tabs[index + 1..]
                .iter()
                .chain(&tabs[..index])
                .find_map(|tab| {
                    std::iter::once(&tab.activation_name)
                        .chain(&tab.session_names)
                        .find(remaining)
                        .cloned()
                })
        })
}

/// Builds one tab per profile project followed by ungrouped open sessions.
pub(in crate::views::terminal) fn visible_tabs(
    profile_projects: Option<&[ProfileProject]>,
    profile_tabs: Option<&ProfileTerminalTabs>,
    project_selections: Option<&HashMap<ProjectId, SessionName>>,
    projects: &[Project],
    available_terminal_sessions: &[SessionName],
    open: &[SessionName],
) -> Vec<VisibleTerminalTab> {
    let Some(profile_projects) = profile_projects else {
        return open.iter().cloned().map(ungrouped_open_tab).collect();
    };

    let mut represented_session_names = available_terminal_sessions.to_vec();
    for name in open.iter().chain(
        profile_tabs
            .into_iter()
            .flat_map(ProfileTerminalTabs::session_names),
    ) {
        if !represented_session_names.contains(name) {
            represented_session_names.push(name.clone());
        }
    }

    let mut visible = profile_projects
        .iter()
        .filter_map(|profile_project| {
            let project = projects
                .iter()
                .find(|candidate| candidate.id() == profile_project.id())?;
            let canonical_name = SessionName::from(project.mux_session_name().clone());
            let session_names =
                project_session_names(project, projects, &represented_session_names);
            let browser_selection =
                project_selections.and_then(|selections| selections.get(project.id()));
            let activation_name = browser_selection
                .filter(|name| session_names.contains(name))
                .cloned()
                .or_else(|| {
                    session_names
                        .iter()
                        .find(|name| open.contains(name))
                        .cloned()
                })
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
    tabs: &[VisibleTerminalTab],
    current: &SessionName,
    direction: TerminalTabDirection,
) -> Option<SessionName> {
    let tabs = tabs.iter().filter(|tab| tab.is_open).collect::<Vec<_>>();
    if tabs.len() < 2 {
        return None;
    }
    let current_index = tabs.iter().position(|tab| tab.contains(current))?;
    let next_index = match direction {
        TerminalTabDirection::Previous => current_index.checked_sub(1)?,
        TerminalTabDirection::Next => current_index + 1,
    };
    tabs.get(next_index).map(|tab| tab.activation_name.clone())
}

/// Selects a project-local neighbor without wrapping at either boundary.
pub(in crate::views::terminal) fn step_project_session(
    profile_tabs: Option<&ProfileTerminalTabs>,
    projects: &[Project],
    available_terminal_sessions: &[SessionName],
    current: &SessionName,
    direction: TerminalTabDirection,
) -> Option<SessionName> {
    let mut represented_session_names = available_terminal_sessions.to_vec();
    for name in profile_tabs
        .into_iter()
        .flat_map(ProfileTerminalTabs::session_names)
    {
        if !represented_session_names.contains(name) {
            represented_session_names.push(name.clone());
        }
    }
    let project = project_for_session(projects, &represented_session_names, current)?;
    let session_names = project_session_names(project, projects, &represented_session_names);
    let current_index = session_names
        .iter()
        .position(|session_name| session_name == current)?;
    let next_index = match direction {
        TerminalTabDirection::Previous => current_index.checked_sub(1)?,
        TerminalTabDirection::Next => current_index.checked_add(1)?,
    };
    session_names.get(next_index).cloned()
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        ProfileId, ProfileTerminalTab, Project, ProjectColor, ProjectId, ProjectMuxSessionName,
        ProjectName,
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
            .map(|value| ProfileProject::new(ProjectId::try_new(*value).unwrap()))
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

    #[test]
    fn deletion_prefers_open_siblings_then_projects_to_the_right_and_wraps() {
        let open = names(&["delta", "atlas", "comet", "beacon", "beacon-1"]);
        let tabs = visible_tabs(
            Some(&profile_projects(&["ATL", "BCN", "CMT", "DLT"])),
            None,
            None,
            &[
                tracked_project("ATL", "atlas"),
                tracked_project("BCN", "beacon"),
                tracked_project("CMT", "comet"),
                tracked_project("DLT", "delta"),
            ],
            &open,
            &open,
        );
        assert_eq!(
            replacement_after_deletion(&tabs, &name("beacon"), &open),
            Some(name("beacon-1"))
        );
        assert_eq!(
            replacement_after_deletion(
                &tabs,
                &name("beacon-1"),
                &names(&["delta", "atlas", "comet", "beacon-1"])
            ),
            Some(name("comet"))
        );
        assert_eq!(
            replacement_after_deletion(
                &tabs,
                &name("beacon"),
                &names(&["atlas", "beacon", "delta"])
            ),
            Some(name("delta"))
        );
        assert_eq!(
            replacement_after_deletion(&tabs, &name("delta"), &open),
            Some(name("atlas"))
        );
        assert_eq!(
            replacement_after_deletion(&tabs, &name("atlas"), &names(&["atlas"])),
            None
        );
    }

    #[test]
    fn cycling_keeps_missing_open_slots_and_wraps_to_the_canonical_session() {
        let tabs = visible_tabs(
            Some(&profile_projects(&["MUX"])),
            None,
            None,
            &[tracked_project("MUX", "mux")],
            &names(&["mux"]),
            &names(&["mux-1", "mux-2"]),
        );
        let tab = &tabs[0];
        assert_eq!(cycle_tab_session(tab, None), name("mux-1"));
        assert_eq!(cycle_tab_session(tab, Some(&name("mux"))), name("mux-1"));
        assert_eq!(cycle_tab_session(tab, Some(&name("mux-1"))), name("mux-2"));
        assert_eq!(cycle_tab_session(tab, Some(&name("mux-2"))), name("mux"));
        assert_eq!(cycle_tab_session(tab, Some(&name("other"))), name("mux-1"));
    }

    #[test]
    fn visible_tabs_group_project_local_sessions_under_the_canonical_tab() {
        let tabs = visible_tabs(
            Some(&profile_projects(&["MUX", "LOM"])),
            None,
            None,
            &[
                tracked_project("MUX", "mux"),
                tracked_project("LOM", "loom"),
            ],
            &names(&["mux", "mux-1", "mux-2"]),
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
    fn horizontal_steps_follow_profile_order_without_wrapping() {
        let profile_projects = profile_projects(&["MUX", "LOM"]);
        let projects = [
            tracked_project("MUX", "mux"),
            tracked_project("LOM", "loom"),
        ];
        let live = names(&["mux", "mux-1", "mux-2", "loom"]);
        let open = names(&["mux", "mux-1", "loom"]);
        let tabs = visible_tabs(Some(&profile_projects), None, None, &projects, &live, &open);

        assert_eq!(
            step_open_terminal_project(&tabs, &name("mux-1"), TerminalTabDirection::Next,),
            Some(name("loom"))
        );
        assert_eq!(
            step_open_terminal_project(&tabs, &name("loom"), TerminalTabDirection::Next,),
            None
        );
        assert_eq!(
            step_open_terminal_project(&tabs, &name("mux-1"), TerminalTabDirection::Previous,),
            None
        );
        assert_eq!(
            step_open_terminal_project(&tabs, &name("loom"), TerminalTabDirection::Previous,),
            Some(name("mux"))
        );
    }

    #[test]
    fn horizontal_steps_skip_closed_projects_and_require_an_open_neighbor() {
        let projects = [
            tracked_project("AA", "first"),
            tracked_project("BB", "closed"),
            tracked_project("CC", "last"),
        ];
        let live = names(&["first", "closed", "last"]);
        let profile = profile_projects(&["AA", "BB", "CC"]);
        for open in [names(&[]), names(&["first"]), names(&["first", "last"])] {
            let tabs = visible_tabs(Some(&profile), None, None, &projects, &live, &open);
            assert_eq!(
                step_open_terminal_project(&tabs, &name("first"), TerminalTabDirection::Next),
                (open.len() == 2).then(|| name("last"))
            );
            assert_eq!(
                step_open_terminal_project(&tabs, &name("first"), TerminalTabDirection::Previous),
                None
            );
            assert_eq!(
                step_open_terminal_project(&tabs, &name("unknown"), TerminalTabDirection::Next),
                None
            );
        }
    }

    #[test]
    fn vertical_steps_are_bounded_within_one_project() {
        let projects = [tracked_project("MUX", "mux")];
        let live = names(&["mux", "mux-1", "mux-2"]);

        assert_eq!(
            step_project_session(
                None,
                &projects,
                &live,
                &name("mux"),
                TerminalTabDirection::Next,
            ),
            Some(name("mux-1"))
        );
        assert_eq!(
            step_project_session(
                None,
                &projects,
                &live,
                &name("mux-1"),
                TerminalTabDirection::Previous,
            ),
            Some(name("mux"))
        );
        assert_eq!(
            step_project_session(
                None,
                &projects,
                &live,
                &name("mux"),
                TerminalTabDirection::Previous,
            ),
            None
        );
        assert_eq!(
            step_project_session(
                None,
                &projects,
                &live,
                &name("mux-2"),
                TerminalTabDirection::Next,
            ),
            None
        );
    }

    #[test]
    fn visible_tabs_keep_profile_order_and_append_ungrouped_open_sessions() {
        assert_eq!(
            visible_tabs(
                Some(&profile_projects(&["AA", "BB", "CC"])),
                None,
                None,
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
            visible_tabs(None, None, None, &[], &[], &names(&["scratch", "logs"]))
                .into_iter()
                .map(|tab| tab.name)
                .collect::<Vec<_>>(),
            names(&["scratch", "logs"])
        );
    }

    #[test]
    fn browser_local_project_selection_wins_after_navigation_away() {
        let project_id = ProjectId::try_new("MUX").unwrap();
        let profile_tabs = ProfileTerminalTabs::try_new(
            ProfileId::try_new(1).unwrap(),
            vec![
                ProfileTerminalTab::new(project_id.clone(), name("mux")),
                ProfileTerminalTab::new(project_id.clone(), name("mux-1")),
            ],
        )
        .unwrap();
        let selections = HashMap::from([(project_id, name("mux-1"))]);

        let tabs = visible_tabs(
            Some(&profile_projects(&["MUX"])),
            Some(&profile_tabs),
            Some(&selections),
            &[tracked_project("MUX", "mux")],
            &names(&["mux", "mux-1"]),
            &names(&["mux", "mux-1"]),
        );

        assert_eq!(tabs[0].activation_name, name("mux-1"));
    }
}
