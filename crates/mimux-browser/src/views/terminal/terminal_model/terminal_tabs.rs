//! Pure terminal-tab grouping and browser-local focus selection.

use std::collections::{HashMap, HashSet};

use mimux_models::{
    GatewayMachine, HostSession, ProfileProject, ProfileTerminalTabs, Project, ProjectId,
    SessionName, TerminalTabTitleMode, terminal::AttachedTerminal,
    terminal_activity::TerminalTitle,
};

use super::project_sessions::{project_for_session, project_session_names};
use crate::shared::{
    sequence::{SequenceDirection, nearest_available},
    view_transition::SwitchAnimation,
};

#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub(in crate::views::terminal) struct VisibleTerminalTab {
    pub(in crate::views::terminal) name: HostSession,
    pub(in crate::views::terminal) project_id: Option<ProjectId>,
    pub(in crate::views::terminal) session_names: Vec<HostSession>,
    pub(in crate::views::terminal) activation_name: HostSession,
    pub(in crate::views::terminal) is_open: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::views::terminal) enum TerminalTabDirection {
    Previous,
    Next,
}

impl From<TerminalTabDirection> for SwitchAnimation {
    fn from(direction: TerminalTabDirection) -> Self {
        match direction {
            TerminalTabDirection::Previous => Self::SlidePrevious,
            TerminalTabDirection::Next => Self::SlideNext,
        }
    }
}

impl From<TerminalTabDirection> for SequenceDirection {
    fn from(direction: TerminalTabDirection) -> Self {
        match direction {
            TerminalTabDirection::Previous => Self::Previous,
            TerminalTabDirection::Next => Self::Next,
        }
    }
}

impl VisibleTerminalTab {
    #[must_use]
    pub fn contains(&self, session_name: &HostSession) -> bool {
        self.session_names.contains(session_name)
    }
}

pub(in crate::views::terminal) fn cycle_tab_session(
    tab: &VisibleTerminalTab,
    active: Option<&HostSession>,
) -> HostSession {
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
    deleted: &HostSession,
    open: &[HostSession],
) -> Option<HostSession> {
    let remaining = |name: &&HostSession| *name != deleted && open.contains(name);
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

/// Builds profile project tabs, other open projects, then standalone sessions.
pub(in crate::views::terminal) fn visible_tabs(
    profile_projects: Option<&[ProfileProject]>,
    profile_tabs: Option<&ProfileTerminalTabs>,
    project_selections: Option<&HashMap<ProjectId, HostSession>>,
    projects: &[Project],
    available_terminal_sessions: &[HostSession],
    open: &[HostSession],
    gateway: &GatewayMachine,
) -> Vec<VisibleTerminalTab> {
    let profile_projects = profile_projects.unwrap_or_default();
    let open_projects = open
        .iter()
        .filter_map(|name| project_for_session(projects, name))
        .map(Project::id)
        .collect::<HashSet<_>>();
    let project_ids = profile_projects.iter().map(ProfileProject::id).chain(
        projects
            .iter()
            .filter(|project| {
                open_projects.contains(project.id())
                    && !profile_projects
                        .iter()
                        .any(|member| member.id() == project.id())
            })
            .map(Project::id),
    );

    let saved_tab_session_names = profile_tabs
        .into_iter()
        .flat_map(ProfileTerminalTabs::sessions)
        .cloned()
        .collect::<Vec<_>>();
    let mut represented_session_names = available_terminal_sessions.to_vec();
    for name in open.iter().chain(&saved_tab_session_names) {
        if !represented_session_names.contains(name) {
            represented_session_names.push(name.clone());
        }
    }

    let mut visible = project_ids
        .filter_map(|project_id| {
            let project = projects
                .iter()
                .find(|candidate| candidate.id() == project_id)?;
            let canonical_name =
                gateway.session(SessionName::from(project.mux_session_name().clone()));
            let session_names = project_session_names(
                project,
                projects,
                &represented_session_names,
                &saved_tab_session_names,
                gateway,
            );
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

fn ungrouped_open_tab(name: HostSession) -> VisibleTerminalTab {
    VisibleTerminalTab {
        name: name.clone(),
        project_id: None,
        session_names: vec![name.clone()],
        activation_name: name,
        is_open: true,
    }
}

/// The glyph a tab shows before the companion's word while its stream shows the session's
/// scratch, as the tmux status line marks its `scratch-<session>` companions.
pub(in crate::views::terminal) const SCRATCH_MARK_GLYPH: &str = "\u{270F}";

/// The identity a tab announces: its own, followed by the companion's word while its stream shows
/// one of the session's companions.
pub(in crate::views::terminal) fn attached_terminal_identity(
    identity: String,
    attached: AttachedTerminal,
) -> String {
    match attached {
        AttachedTerminal::Session => identity,
        AttachedTerminal::Companion(companion) => format!("{identity} {companion}"),
    }
}

/// Names a tab for assistive technology by the session it identifies, followed by the program
/// title whenever the title mode shows one, so a title never replaces the identity.
pub(in crate::views::terminal) fn terminal_tab_accessible_name(
    title_mode: TerminalTabTitleMode,
    identity: &str,
    terminal_title: Option<&TerminalTitle>,
) -> String {
    match title_mode {
        TerminalTabTitleMode::Name => identity.to_owned(),
        TerminalTabTitleMode::Terminal | TerminalTabTitleMode::NameAndTerminal => {
            TerminalTabTitleMode::NameAndTerminal.label(identity, terminal_title)
        }
    }
}

/// Steps to the adjacent running session in open projects without wrapping, including closed
/// session tabs, while skipping closed projects and stopped sessions.
pub(in crate::views::terminal) fn step_workspace_session(
    tabs: &[VisibleTerminalTab],
    running: &[HostSession],
    current: &HostSession,
    direction: TerminalTabDirection,
) -> Option<HostSession> {
    let sessions = tabs
        .iter()
        .filter(|tab| tab.is_open)
        .flat_map(|tab| &tab.session_names)
        .collect::<Vec<_>>();
    let current = sessions.iter().position(|name| *name == current)?;
    let next = nearest_available(&sessions, current, direction.into(), |name| {
        running.contains(name)
    })?;
    Some(sessions[next].clone())
}

/// Which way `target` lies from `current` in rail order: by tab, then by session within a tab.
pub(in crate::views::terminal) fn workspace_session_direction(
    tabs: &[VisibleTerminalTab],
    current: &HostSession,
    target: &HostSession,
) -> Option<TerminalTabDirection> {
    let place = |name: &HostSession| {
        tabs.iter().enumerate().find_map(|(tab_index, tab)| {
            let session_index = tab.session_names.iter().position(|session| session == name);
            (session_index.is_some() || tab.activation_name == *name)
                .then(|| (tab_index, session_index.unwrap_or_default()))
        })
    };
    match place(target)?.cmp(&place(current)?) {
        std::cmp::Ordering::Less => Some(TerminalTabDirection::Previous),
        std::cmp::Ordering::Equal => None,
        std::cmp::Ordering::Greater => Some(TerminalTabDirection::Next),
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        ProfileId, ProfileTerminalTab, Project, ProjectColor, ProjectId, ProjectMuxSessionName,
        ProjectName,
    };

    use super::*;

    fn name(value: &str) -> HostSession {
        HostSession::local(SessionName::try_new(value.to_owned()).unwrap())
    }

    #[test]
    fn accessible_names_keep_the_identity_before_a_shown_title() {
        let title = TerminalTitle::from_text("\u{2733} Fix bug");
        let accessible = |title_mode, title: Option<&TerminalTitle>| {
            terminal_tab_accessible_name(title_mode, "Mimux (work-2)", title)
        };
        assert_eq!(
            accessible(TerminalTabTitleMode::Name, title.as_ref()),
            "Mimux (work-2)"
        );
        for title_mode in [
            TerminalTabTitleMode::Terminal,
            TerminalTabTitleMode::NameAndTerminal,
        ] {
            assert_eq!(
                accessible(title_mode, title.as_ref()),
                "Mimux (work-2) | \u{2733} Fix bug"
            );
            assert_eq!(accessible(title_mode, None), "Mimux (work-2)");
        }
    }

    #[test]
    fn a_tab_in_a_companion_announces_the_companion_before_a_shown_title() {
        let title = TerminalTitle::from_text("vim");
        let identity = attached_terminal_identity("work-2".to_owned(), AttachedTerminal::SCRATCH);

        assert_eq!(
            terminal_tab_accessible_name(
                TerminalTabTitleMode::NameAndTerminal,
                &identity,
                title.as_ref()
            ),
            "work-2 scratch | vim"
        );
        assert_eq!(
            attached_terminal_identity(
                "work-2".to_owned(),
                AttachedTerminal::Companion(mimux_models::terminal::SessionCompanion::Tool(
                    mimux_models::terminal_activity::TerminalTool::Gtl
                ))
            ),
            "work-2 gtl"
        );
        assert_eq!(
            attached_terminal_identity("work-2".to_owned(), AttachedTerminal::Session),
            "work-2"
        );
    }

    fn names(values: &[&str]) -> Vec<HostSession> {
        values.iter().map(|value| name(value)).collect()
    }

    fn profile_projects(ids: &[&str]) -> Vec<ProfileProject> {
        ids.iter()
            .map(|value| ProfileProject::new(ProjectId::try_new((*value).to_owned()).unwrap()))
            .collect()
    }

    fn tracked_projects(ids: &[&str]) -> Vec<Project> {
        ids.iter()
            .map(|id| tracked_project(id, &id.to_ascii_lowercase()))
            .collect()
    }

    fn tracked_project(id: &str, mux_session_name: &str) -> Project {
        Project::new(
            ProjectId::try_new(id.to_owned()).unwrap(),
            ProjectName::try_new(id.to_owned()).unwrap(),
            ProjectMuxSessionName::try_new(mux_session_name.to_owned()).unwrap(),
            mimux_models::ProjectPath::try_new(format!("/projects/{id}").into()).unwrap(),
            Some(ProjectColor::default()),
            mimux_models::ProjectStatus::Active,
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
            &GatewayMachine::default(),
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
            &GatewayMachine::default(),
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
            &GatewayMachine::default(),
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
    fn session_steps_follow_rail_order_across_projects_and_standalone_sessions() {
        let projects = tracked_projects(&["AA", "BB"]);
        let open = names(&["bb-1", "scratch", "aa-2", "aa", "bb", "aa-1"]);
        let tabs = visible_tabs(
            Some(&profile_projects(&["AA", "BB"])),
            None,
            None,
            &projects,
            &open,
            &open,
            &GatewayMachine::default(),
        );
        for (current, direction, expected) in [
            ("aa", TerminalTabDirection::Previous, None),
            ("aa", TerminalTabDirection::Next, Some("aa-1")),
            ("aa-1", TerminalTabDirection::Previous, Some("aa")),
            ("aa-2", TerminalTabDirection::Next, Some("bb")),
            ("bb", TerminalTabDirection::Previous, Some("aa-2")),
            ("bb-1", TerminalTabDirection::Next, Some("scratch")),
            ("scratch", TerminalTabDirection::Previous, Some("bb-1")),
            ("scratch", TerminalTabDirection::Next, None),
            ("unknown", TerminalTabDirection::Next, None),
        ] {
            assert_eq!(
                step_workspace_session(&tabs, &open, &name(current), direction),
                expected.map(name),
                "{current} {direction:?}"
            );
        }
    }

    #[test]
    fn session_chips_steps_and_cycling_follow_the_saved_tab_order() {
        let projects = tracked_projects(&["AA", "BB"]);
        let saved_tab = |project_id: &str, session: &str| {
            ProfileTerminalTab::new(
                ProjectId::try_new(project_id.to_owned()).unwrap(),
                name(session),
            )
        };
        let profile_tabs = ProfileTerminalTabs::try_new(
            ProfileId::try_new(1).unwrap(),
            vec![
                saved_tab("AA", "aa-2"),
                saved_tab("AA", "aa"),
                saved_tab("BB", "bb-1"),
            ],
        )
        .unwrap();
        let running = names(&["aa", "aa-1", "aa-2", "bb", "bb-1"]);
        let open = names(&["aa", "aa-2", "bb-1"]);
        let tabs = visible_tabs(
            Some(&profile_projects(&["AA", "BB"])),
            Some(&profile_tabs),
            None,
            &projects,
            &running,
            &open,
            &GatewayMachine::default(),
        );

        assert_eq!(tabs[0].session_names, names(&["aa-2", "aa", "aa-1"]));
        assert_eq!(tabs[0].activation_name, name("aa-2"));
        assert_eq!(tabs[1].session_names, names(&["bb-1", "bb"]));
        assert_eq!(
            cycle_tab_session(&tabs[0], Some(&name("aa-1"))),
            name("aa-2")
        );
        for (current, direction, expected) in [
            ("aa-2", TerminalTabDirection::Previous, None),
            ("aa-2", TerminalTabDirection::Next, Some("aa")),
            ("aa-1", TerminalTabDirection::Next, Some("bb-1")),
            ("bb-1", TerminalTabDirection::Previous, Some("aa-1")),
            ("bb-1", TerminalTabDirection::Next, Some("bb")),
        ] {
            assert_eq!(
                step_workspace_session(&tabs, &running, &name(current), direction),
                expected.map(name),
                "{current} {direction:?}"
            );
        }
    }

    #[test]
    fn session_steps_skip_closed_projects_but_include_closed_siblings_in_open_projects() {
        let projects = tracked_projects(&["ZZ", "AA", "BB", "CC", "DD", "EE"]);
        let running = names(&[
            "zz", "zz-1", "aa", "aa-1", "aa-2", "cc", "dd", "dd-1", "dd-3", "ee", "ee-1", "scratch",
        ]);
        let open = names(&["aa", "dd-1", "dd-2", "scratch"]);
        let tabs = visible_tabs(
            Some(&profile_projects(&["ZZ", "AA", "BB", "CC", "DD", "EE"])),
            None,
            None,
            &projects,
            &running,
            &open,
            &GatewayMachine::default(),
        );
        for (current, direction, expected) in [
            ("aa", TerminalTabDirection::Previous, None),
            ("aa", TerminalTabDirection::Next, Some("aa-1")),
            ("aa-1", TerminalTabDirection::Previous, Some("aa")),
            ("aa-1", TerminalTabDirection::Next, Some("aa-2")),
            ("aa-2", TerminalTabDirection::Previous, Some("aa-1")),
            ("aa-2", TerminalTabDirection::Next, Some("dd")),
            ("dd", TerminalTabDirection::Previous, Some("aa-2")),
            ("dd", TerminalTabDirection::Next, Some("dd-1")),
            ("dd-1", TerminalTabDirection::Previous, Some("dd")),
            ("dd-1", TerminalTabDirection::Next, Some("dd-3")),
            ("dd-2", TerminalTabDirection::Previous, Some("dd-1")),
            ("dd-2", TerminalTabDirection::Next, Some("dd-3")),
            ("dd-3", TerminalTabDirection::Previous, Some("dd-1")),
            ("dd-3", TerminalTabDirection::Next, Some("scratch")),
            ("scratch", TerminalTabDirection::Previous, Some("dd-3")),
            ("scratch", TerminalTabDirection::Next, None),
        ] {
            assert_eq!(
                step_workspace_session(&tabs, &running, &name(current), direction),
                expected.map(name),
                "{current} {direction:?}"
            );
        }
    }

    #[test]
    fn switch_directions_follow_rail_order_across_projects_and_closed_tabs() {
        let projects = tracked_projects(&["AA", "BB", "CC"]);
        let saved_tab = |project_id: &str, session: &str| {
            ProfileTerminalTab::new(
                ProjectId::try_new(project_id.to_owned()).unwrap(),
                name(session),
            )
        };
        let profile_tabs = ProfileTerminalTabs::try_new(
            ProfileId::try_new(1).unwrap(),
            vec![saved_tab("AA", "aa-2"), saved_tab("AA", "aa")],
        )
        .unwrap();
        let running = names(&["aa", "aa-1", "aa-2", "cc", "scratch"]);
        let open = names(&["aa", "aa-2", "scratch"]);
        let tabs = visible_tabs(
            Some(&profile_projects(&["AA", "BB", "CC"])),
            Some(&profile_tabs),
            None,
            &projects,
            &running,
            &open,
            &GatewayMachine::default(),
        );
        for (current, target, expected) in [
            ("aa-2", "aa", Some(TerminalTabDirection::Next)),
            ("aa-1", "aa-2", Some(TerminalTabDirection::Previous)),
            ("aa", "cc", Some(TerminalTabDirection::Next)),
            ("scratch", "cc", Some(TerminalTabDirection::Previous)),
            ("cc", "scratch", Some(TerminalTabDirection::Next)),
            ("aa", "aa", None),
            ("aa", "unknown", None),
            ("unknown", "aa", None),
        ] {
            assert_eq!(
                workspace_session_direction(&tabs, &name(current), &name(target)),
                expected,
                "{current} to {target}"
            );
        }
    }

    #[test]
    fn session_steps_without_a_profile_use_open_tab_order_and_stop_at_the_edges() {
        let open = names(&["scratch", "work"]);
        let tabs = visible_tabs(
            None,
            None,
            None,
            &[],
            &open,
            &open,
            &GatewayMachine::default(),
        );
        assert_eq!(
            step_workspace_session(&tabs, &open, &name("scratch"), TerminalTabDirection::Next),
            Some(name("work"))
        );
        assert_eq!(
            step_workspace_session(&tabs, &open, &name("work"), TerminalTabDirection::Previous),
            Some(name("scratch"))
        );
        for direction in [TerminalTabDirection::Previous, TerminalTabDirection::Next] {
            assert_eq!(
                step_workspace_session(&tabs, &names(&["scratch"]), &name("scratch"), direction),
                None
            );
        }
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
                &GatewayMachine::default(),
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
    fn opening_a_project_outside_the_profile_keeps_its_workspace_controls() {
        let projects = tracked_projects(&["AA", "BB", "CC"]);
        let profile = profile_projects(&["BB"]);
        let available = names(&["aa", "aa-1", "aa-2", "cc"]);
        let open = names(&["aa-2", "scratch"]);
        let tabs = visible_tabs(
            Some(&profile),
            None,
            None,
            &projects,
            &available,
            &open,
            &GatewayMachine::default(),
        );
        assert_eq!(
            tabs.iter().map(|tab| tab.name.clone()).collect::<Vec<_>>(),
            names(&["bb", "aa", "scratch"])
        );
        assert_eq!(tabs[1].project_id.as_ref(), Some(projects[0].id()));
        assert_eq!(tabs[1].session_names, names(&["aa", "aa-1", "aa-2"]));
        assert_eq!(tabs[1].activation_name, name("aa-2"));
        assert!(tabs[1].is_open);
        assert_eq!(tabs[2].project_id, None);

        let closed = visible_tabs(
            Some(&profile),
            None,
            None,
            &projects,
            &available,
            &[],
            &GatewayMachine::default(),
        );
        assert_eq!(
            closed
                .iter()
                .map(|tab| tab.name.clone())
                .collect::<Vec<_>>(),
            names(&["bb"])
        );
        let no_profile = visible_tabs(
            None,
            None,
            None,
            &projects,
            &available,
            &open,
            &GatewayMachine::default(),
        );
        assert_eq!(no_profile[0].project_id.as_ref(), Some(projects[0].id()));
    }

    #[test]
    fn visible_tabs_without_a_profile_match_open_sessions() {
        assert_eq!(
            visible_tabs(
                None,
                None,
                None,
                &[],
                &[],
                &names(&["scratch", "logs"]),
                &GatewayMachine::default()
            )
            .into_iter()
            .map(|tab| tab.name)
            .collect::<Vec<_>>(),
            names(&["scratch", "logs"])
        );
    }

    #[test]
    fn browser_local_project_selection_wins_after_navigation_away() {
        let project_id = ProjectId::try_new("MUX".to_owned()).unwrap();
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
            &GatewayMachine::default(),
        );

        assert_eq!(tabs[0].activation_name, name("mux-1"));
    }
}
