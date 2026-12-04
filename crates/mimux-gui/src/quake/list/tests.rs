//! The quake list's rows, selection, and commands against a fixed catalog and set of tabs.

use mimux_application::ghostty::ports::NativeTabProject;
use mimux_models::{
    Profile, ProfileFileFilter, ProfileId, ProfileName, Project, ProjectAppearance,
    ProjectMuxSessionName, ProjectName, ProjectPath, ProjectStatus, RemoteHostListing,
    RemoteHostSessions, profiles::appearance::ProfileAppearance, terminal::AttachedTerminal,
    terminal_catalog::TerminalCatalog,
};

use super::*;
use crate::test_fixtures::{host, local, project_id, remote, session_name};

/// `Work` holds the project `atlas`; this machine runs `atlas`, `quake`, and `quake-1`;
/// `laptop` runs `quake` and `rig` does not answer.
fn catalog() -> TerminalCatalog {
    let project = Project::new(
        project_id("ATL"),
        ProjectName::try_new("Atlas".to_owned()).unwrap(),
        ProjectMuxSessionName::try_new("atlas".to_owned()).unwrap(),
        ProjectPath::try_new("/work/atlas".into()).unwrap(),
        Some(ProjectColor::default()),
        ProjectStatus::Active,
    );
    let profile = Profile::try_new(
        ProfileId::try_new(1).unwrap(),
        ProfileName::try_new("Work".to_owned()).unwrap(),
        [project.id().clone()],
        ProfileFileFilter::ProfileProjects,
        ProfileAppearance::try_new("code", "#ef72a8").unwrap(),
    )
    .unwrap();
    TerminalCatalog::from_sources(
        ProfileId::try_new(1).unwrap(),
        vec![profile],
        &[project],
        &[
            session_name("atlas"),
            session_name("quake"),
            session_name("quake-1"),
        ],
        vec![
            RemoteHostSessions {
                connection: mimux_models::RemoteHostConnection::default(),
                host: host("laptop"),
                listing: RemoteHostListing::Running(vec![session_name("quake")]),
                wake: mimux_models::RemoteHostWake::default(),
                wakeable_hosts: Vec::new(),
            },
            RemoteHostSessions {
                connection: mimux_models::RemoteHostConnection::default(),
                host: host("rig"),
                listing: RemoteHostListing::Unreachable {
                    cause: mimux_models::RemoteHostUnavailableCause::NotAnswering,
                    reason: "connection refused".to_owned(),
                    last_known_sessions: Vec::new(),
                },
                wake: mimux_models::RemoteHostWake::default(),
                wakeable_hosts: Vec::new(),
            },
        ],
        &[],
    )
}

struct Fixture {
    catalog: TerminalCatalog,
    sessions: Vec<HostSession>,
    selected: usize,
    scratch: Vec<HostSession>,
    /// Whether each tab shows its session's scratch companion.
    scratch_shown: bool,
    /// The project the quake opened each of these sessions' tabs in.
    opened_in: Vec<(HostSession, NativeTabProject)>,
    list: QuakeList,
}

impl Fixture {
    /// The quake shows `quake` here, `atlas` here, and `quake` on `laptop`.
    fn new() -> Self {
        Self {
            catalog: catalog(),
            sessions: vec![local("quake"), local("atlas"), remote("laptop", "quake")],
            selected: 0,
            scratch: vec![local("quake"), local("quake-1"), remote("laptop", "quake")],
            scratch_shown: false,
            opened_in: Vec::new(),
            list: QuakeList::default(),
        }
    }

    fn command(&mut self, command: QuakeListCommand) -> Option<QuakeListEffect> {
        let Self {
            catalog,
            sessions,
            selected,
            scratch,
            scratch_shown,
            opened_in,
            list,
        } = self;
        list.command(
            command,
            &context(
                catalog,
                sessions,
                *selected,
                scratch,
                *scratch_shown,
                opened_in,
            ),
        )
    }

    fn view(&self) -> Option<QuakeListView> {
        self.list.view(&context(
            &self.catalog,
            &self.sessions,
            self.selected,
            &self.scratch,
            self.scratch_shown,
            &self.opened_in,
        ))
    }

    /// Each row as `title (machine) -> verb`, naming the machine only where the row does.
    fn rows(&self) -> Vec<String> {
        self.view()
            .unwrap()
            .rows
            .iter()
            .map(|row| {
                let machine = machine_label(row.machine.as_ref());
                format!("{}{machine} -> {}", row.title, row.verb)
            })
            .collect()
    }
}

/// A new tab's folder, inherited from the pane the tab of `session` shows.
fn inherited(session: HostSession, attached: AttachedTerminal) -> ScratchFolder {
    ScratchFolder::Inherited(ShownTerminal { session, attached })
}

/// The quake shows `sessions` as tabs numbered from 1, `selected` among them, each showing its
/// session's scratch companion when `scratch_shown` and opened in the project `opened_in` pairs
/// with its session.
fn context<'a>(
    catalog: &'a TerminalCatalog,
    sessions: &'a [HostSession],
    selected: usize,
    scratch: &'a [HostSession],
    scratch_shown: bool,
    opened_in: &[(HostSession, NativeTabProject)],
) -> QuakeContext<'a> {
    QuakeContext {
        holds_local_shells: false,
        tabs: sessions
            .iter()
            .enumerate()
            .map(|(index, session)| QuakeTab {
                id: NativeTabId::for_tests(index as u64 + 1),
                session: session.clone(),
                mark: None,
                selected: index == selected,
                stopped: false,
                attached: if scratch_shown {
                    AttachedTerminal::SCRATCH
                } else {
                    AttachedTerminal::Session
                },
                project: opened_in
                    .iter()
                    .find(|(opened, _)| opened == session)
                    .map(|(_, project)| project.clone()),
            })
            .collect(),
        catalog: Some(catalog),
        sessions_outside_projects: scratch,
        shelves: Vec::new(),
    }
}

impl QuakeRow {
    /// The footer's keys while this row is selected.
    fn footer_keys(&self, fixture: &Fixture) -> Vec<String> {
        let view = fixture.view().unwrap();
        assert_eq!(view.selected_row(), Some(self));
        view.footer
            .into_iter()
            .map(|hint| hint.keys.to_owned())
            .collect()
    }
}

fn machine_label(machine: Option<&Machine>) -> String {
    match machine {
        Some(Machine::Local) => " (here)".to_owned(),
        Some(Machine::Remote {
            host,
            offline: true,
        }) => format!(" ({host}, offline)"),
        Some(Machine::Remote {
            host,
            offline: false,
        }) => format!(" ({host})"),
        None => String::new(),
    }
}

#[test]
fn the_list_leads_with_project_shells_then_groups_sessions_by_machine_and_offers_the_rest() {
    let mut fixture = Fixture::new();
    assert_eq!(fixture.view(), None);
    assert_eq!(
        fixture.command(QuakeListCommand::Toggle),
        Some(QuakeListEffect::RefreshSessions),
        "an opening list asks for current sessions"
    );
    assert_eq!(
        fixture.rows(),
        [
            "New shell in Atlas (here) -> Start",
            "quake -> Shown",
            "atlas -> Switch",
            "quake -> Switch",
            "quake-1 (here) -> Attach",
            "New session (here) -> Start",
            "New session (laptop) -> Start",
            "Attach a running session -> Open",
        ]
    );
    let list = fixture.view().unwrap();
    assert_eq!(
        list.selected,
        Some(1),
        "the list opens on the shown session"
    );
    assert_eq!(list.rows[2].shortcut, Some(2));
    let sections: Vec<_> = list.rows[..4].iter().map(|row| &row.section).collect();
    assert_eq!(
        sections,
        [
            &QuakeSection::ProjectShells,
            &QuakeSection::Sessions(Machine::Local),
            &QuakeSection::Sessions(Machine::Local),
            &QuakeSection::Sessions(Machine::Remote {
                host: host("laptop"),
                offline: false
            }),
        ],
        "the quake's sessions name their machine in their section's header"
    );
    assert_eq!(list.rows[2].detail, None, "Atlas would repeat atlas");
    assert_eq!(list.rows[1].detail.as_deref(), Some("Scratch session"));
}

#[test]
fn project_shells_start_on_a_host_that_left_and_right_choose_and_the_quake_keeps() {
    let mut fixture = Fixture::new();
    fixture.command(QuakeListCommand::Toggle);
    fixture.command(QuakeListCommand::Select(0));
    let shell = |fixture: &Fixture| fixture.view().unwrap().rows[0].clone();
    assert_eq!(shell(&fixture).machine, Some(Machine::Local));
    assert_eq!(
        shell(&fixture).detail,
        None,
        "its host marker names its machine"
    );
    let laptop = Some(Machine::Remote {
        host: host("laptop"),
        offline: false,
    });
    fixture.command(QuakeListCommand::CycleHost { forward: true });
    assert_eq!(
        shell(&fixture).machine,
        laptop,
        "rig does not answer, so laptop follows this machine"
    );
    let footer = fixture.view().unwrap().footer;
    assert!(footer.iter().any(|hint| hint.keys == "← →"), "{footer:?}");
    fixture.command(QuakeListCommand::CycleHost { forward: true });
    assert_eq!(shell(&fixture).machine, Some(Machine::Local), "it wraps");
    fixture.command(QuakeListCommand::CycleHost { forward: false });
    assert_eq!(shell(&fixture).machine, laptop);
    assert_eq!(
        fixture.view().unwrap().selected,
        Some(0),
        "the shell stays selected"
    );
    let atlas = project_id("ATL");
    assert_eq!(
        fixture.command(QuakeListCommand::Activate),
        Some(QuakeListEffect::StartProjectShell {
            project: atlas,
            host: Some(host("laptop")),
            insert_after: None,
        }),
        "a shell row's session joins its machine's last"
    );
    assert_eq!(fixture.view(), None);
    fixture.command(QuakeListCommand::Toggle);
    assert_eq!(shell(&fixture).machine, laptop, "closing keeps the host");

    fixture.command(QuakeListCommand::Select(1));
    fixture.command(QuakeListCommand::CycleHost { forward: true });
    assert_eq!(
        shell(&fixture).machine,
        laptop,
        "a session row's host marker leaves the shell's host"
    );
}

/// The selected row after selecting the row titled `title` under `section`.
fn select_row(fixture: &mut Fixture, title: &str, section: &QuakeSection) -> QuakeRow {
    let index = fixture
        .view()
        .unwrap()
        .rows
        .iter()
        .position(|row| row.title == title && &row.section == section)
        .unwrap();
    fixture.command(QuakeListCommand::Select(index));
    fixture.view().unwrap().selected_row().unwrap().clone()
}

fn selected_row(fixture: &Fixture) -> QuakeRow {
    fixture.view().unwrap().selected_row().unwrap().clone()
}

#[test]
fn a_session_rows_host_marker_moves_until_the_selection_leaves_it() {
    let mut fixture = Fixture::new();
    fixture.command(QuakeListCommand::Toggle);
    let here = QuakeSection::Sessions(Machine::Local);
    let row = select_row(&mut fixture, "atlas", &here);
    assert_eq!(row.machine, None, "its section names its machine");
    assert!(
        row.footer_keys(&fixture).contains(&"← →".to_owned()),
        "laptop answers, so the row can move"
    );

    fixture.command(QuakeListCommand::CycleHost { forward: true });
    let laptop = Some(Machine::Remote {
        host: host("laptop"),
        offline: false,
    });
    let moved = selected_row(&fixture);
    assert_eq!(
        moved.machine, laptop,
        "rig does not answer, so laptop follows"
    );
    assert_eq!(moved.verb, "Open");
    assert_eq!(moved.title, "atlas");
    let footer = moved.footer_keys(&fixture);
    assert!(
        ["Enter", "← →", "Del", "Ctrl+Del"]
            .iter()
            .all(|key| footer.contains(&(*key).to_owned())),
        "{footer:?}"
    );
    assert_eq!(
        fixture.command(QuakeListCommand::CloseSession),
        Some(QuakeListEffect::CloseTab(NativeTabId::for_tests(2))),
        "Delete still closes the row's own tab"
    );

    select_row(&mut fixture, "atlas", &here);
    fixture.command(QuakeListCommand::CycleHost { forward: true });
    fixture.command(QuakeListCommand::CycleHost { forward: true });
    assert_eq!(
        selected_row(&fixture).machine,
        None,
        "it wraps to the session's own machine"
    );
    assert_eq!(selected_row(&fixture).verb, "Switch");

    fixture.command(QuakeListCommand::CycleHost { forward: false });
    assert_eq!(selected_row(&fixture).machine, laptop);
    fixture.command(QuakeListCommand::Down);
    fixture.command(QuakeListCommand::Up);
    assert_eq!(
        selected_row(&fixture).machine,
        None,
        "leaving the row lets its pick go"
    );

    fixture.command(QuakeListCommand::CycleHost { forward: true });
    assert_eq!(
        fixture.command(QuakeListCommand::Activate),
        Some(QuakeListEffect::OpenProjectSession {
            project: project_id("ATL"),
            host: Some(host("laptop")),
        }),
        "laptop shows no atlas tab, so Enter opens atlas there"
    );
    assert_eq!(fixture.view(), None);
    fixture.command(QuakeListCommand::Toggle);
    assert_eq!(
        select_row(&mut fixture, "atlas", &here).machine,
        None,
        "closing the list lets the pick go"
    );
}

#[test]
fn a_project_rows_pick_switches_to_the_projects_tab_on_that_host() {
    let mut fixture = Fixture::new();
    fixture.sessions.push(remote("laptop", "atlas"));
    fixture.command(QuakeListCommand::Toggle);
    select_row(
        &mut fixture,
        "atlas",
        &QuakeSection::Sessions(Machine::Local),
    );
    fixture.command(QuakeListCommand::CycleHost { forward: true });
    assert_eq!(selected_row(&fixture).verb, "Switch");
    assert_eq!(
        fixture.command(QuakeListCommand::Activate),
        Some(QuakeListEffect::SelectTab(NativeTabId::for_tests(4)))
    );
}

#[test]
fn a_scratch_rows_pick_starts_a_scratch_session_on_that_machine() {
    let mut fixture = Fixture::new();
    fixture.command(QuakeListCommand::Toggle);
    let laptop_section = QuakeSection::Sessions(Machine::Remote {
        host: host("laptop"),
        offline: false,
    });
    select_row(&mut fixture, "quake", &laptop_section);
    fixture.command(QuakeListCommand::CycleHost { forward: true });
    let moved = selected_row(&fixture);
    assert_eq!(
        (moved.machine, moved.verb),
        (Some(Machine::Local), "Start"),
        "laptop's quake moves on to this machine"
    );
    assert_eq!(
        fixture.command(QuakeListCommand::Activate),
        Some(QuakeListEffect::Start {
            host: None,
            insert_after: None,
            folder: ScratchFolder::Home,
        })
    );

    fixture.command(QuakeListCommand::Toggle);
    select_row(
        &mut fixture,
        "quake",
        &QuakeSection::Sessions(Machine::Local),
    );
    fixture.command(QuakeListCommand::CycleHost { forward: false });
    assert_eq!(
        fixture.command(QuakeListCommand::Activate),
        Some(QuakeListEffect::Start {
            host: Some(host("laptop")),
            insert_after: None,
            folder: ScratchFolder::Home,
        })
    );
}

#[test]
fn a_session_row_stays_put_while_no_other_machine_answers() {
    let mut fixture = Fixture::new();
    fixture.catalog.remote_hosts.clear();
    fixture.sessions.truncate(2);
    fixture.command(QuakeListCommand::Toggle);
    let row = select_row(
        &mut fixture,
        "atlas",
        &QuakeSection::Sessions(Machine::Local),
    );
    assert!(!row.footer_keys(&fixture).contains(&"← →".to_owned()));
    fixture.command(QuakeListCommand::CycleHost { forward: true });
    assert_eq!(selected_row(&fixture), row);
}

#[test]
fn a_new_tab_starts_right_after_the_shown_tab_in_its_project_or_folder_and_machine() {
    let mut fixture = Fixture::new();
    fixture.sessions.push(remote("laptop", "atlas"));
    let atlas = project_id("ATL");
    for (selected, effect) in [
        (
            0,
            QuakeListEffect::Start {
                host: None,
                insert_after: Some(local("quake")),
                folder: inherited(local("quake"), AttachedTerminal::Session),
            },
        ),
        (
            1,
            QuakeListEffect::StartProjectShell {
                project: atlas.clone(),
                host: None,
                insert_after: Some(local("atlas")),
            },
        ),
        (
            2,
            QuakeListEffect::Start {
                host: Some(host("laptop")),
                insert_after: Some(remote("laptop", "quake")),
                folder: inherited(remote("laptop", "quake"), AttachedTerminal::Session),
            },
        ),
        (
            3,
            QuakeListEffect::StartProjectShell {
                project: atlas.clone(),
                host: Some(host("laptop")),
                insert_after: Some(remote("laptop", "atlas")),
            },
        ),
    ] {
        fixture.selected = selected;
        fixture.command(QuakeListCommand::Toggle);
        assert_eq!(
            fixture.command(QuakeListCommand::NewTab),
            Some(effect),
            "tab {selected}"
        );
        assert_eq!(fixture.view(), None, "the list steps aside");
    }

    fixture.scratch_shown = true;
    fixture.selected = 0;
    assert_eq!(
        fixture.command(QuakeListCommand::NewTab),
        Some(QuakeListEffect::Start {
            host: None,
            insert_after: Some(local("quake")),
            folder: inherited(local("quake"), AttachedTerminal::SCRATCH),
        }),
        "a tab showing its scratch companion starts in the companion's folder"
    );

    fixture.selected = usize::MAX;
    assert_eq!(
        fixture.command(QuakeListCommand::NewTab),
        Some(QuakeListEffect::RefreshSessions),
        "with no tab shown, it opens the list"
    );
    assert!(fixture.view().is_some());
}

#[test]
fn a_new_tab_on_a_project_shell_the_catalog_does_not_list_yet_starts_the_projects_next_shell() {
    let mut fixture = Fixture::new();
    let just_started = remote("laptop", "atlas-1");
    fixture.sessions.push(just_started.clone());
    fixture.opened_in.push((
        just_started.clone(),
        NativeTabProject {
            id: project_id("ATL"),
            name: ProjectName::try_new("Atlas".to_owned()).unwrap(),
            appearance: ProjectAppearance::default(),
        },
    ));
    fixture.selected = 3;
    assert_eq!(
        fixture.command(QuakeListCommand::NewTab),
        Some(QuakeListEffect::StartProjectShell {
            project: project_id("ATL"),
            host: Some(host("laptop")),
            insert_after: Some(just_started),
        })
    );
}

#[test]
fn toggling_opens_the_list_on_the_shown_session_and_closes_it() {
    let mut fixture = Fixture::new();
    fixture.selected = 1;
    fixture.command(QuakeListCommand::Toggle);
    assert_eq!(
        fixture.view().unwrap().selected_row().unwrap().title,
        "atlas"
    );
    fixture.command(QuakeListCommand::Toggle);
    assert_eq!(fixture.view(), None);
}

#[test]
fn rows_switch_attach_start_or_open_the_picker_and_close_the_list() {
    let mut fixture = Fixture::new();
    let activate = |fixture: &mut Fixture, title: &str, machine: Option<Machine>| {
        fixture.command(QuakeListCommand::Toggle);
        let index = fixture
            .view()
            .unwrap()
            .rows
            .iter()
            .position(|row| row.title == title && (machine.is_none() || row.machine == machine))
            .unwrap();
        fixture.command(QuakeListCommand::Select(index));
        fixture.command(QuakeListCommand::Activate)
    };
    assert_eq!(
        activate(&mut fixture, "atlas", None),
        Some(QuakeListEffect::SelectTab(NativeTabId::for_tests(2)))
    );
    assert_eq!(fixture.view(), None);
    assert_eq!(
        activate(&mut fixture, "quake-1", None),
        Some(QuakeListEffect::Attach(local("quake-1")))
    );
    let laptop = Some(Machine::Remote {
        host: host("laptop"),
        offline: false,
    });
    assert_eq!(
        activate(&mut fixture, "New session", laptop),
        Some(QuakeListEffect::Start {
            host: Some(host("laptop")),
            insert_after: None,
            folder: ScratchFolder::Home,
        })
    );
    assert_eq!(
        activate(&mut fixture, "Attach a running session", None),
        Some(QuakeListEffect::OpenPicker)
    );
    fixture.command(QuakeListCommand::Toggle);
    assert!(
        fixture
            .view()
            .unwrap()
            .rows
            .iter()
            .all(|row| row.key != QuakeRowKey::New(Some(host("rig"))))
    );
}

#[test]
fn digits_jump_to_a_session_and_delete_closes_the_selected_one() {
    let mut fixture = Fixture::new();
    fixture.command(QuakeListCommand::Toggle);
    fixture.command(QuakeListCommand::Down);
    assert_eq!(
        fixture.command(QuakeListCommand::CloseSession),
        Some(QuakeListEffect::CloseTab(NativeTabId::for_tests(2)))
    );
    assert!(fixture.view().is_some(), "closing keeps the list open");
    assert_eq!(
        selected_row(&fixture).section,
        QuakeSection::Sessions(Machine::Remote {
            host: host("laptop"),
            offline: false,
        }),
        "the selection moves to the session after the closed one"
    );
    fixture.sessions.remove(1);
    assert_eq!(
        fixture.command(QuakeListCommand::CloseSession),
        Some(QuakeListEffect::CloseTab(NativeTabId::for_tests(2))),
        "so Delete again closes that one"
    );
    assert_eq!(
        (selected_row(&fixture).title, selected_row(&fixture).section),
        ("quake".to_owned(), QuakeSection::Sessions(Machine::Local)),
        "the last session's selection moves to the one before it"
    );
    fixture.sessions.remove(1);
    assert_eq!(
        fixture.command(QuakeListCommand::CloseSession),
        Some(QuakeListEffect::CloseTab(NativeTabId::for_tests(1)))
    );
    fixture.sessions = vec![local("quake"), local("atlas"), remote("laptop", "quake")];
    assert_eq!(
        fixture.command(QuakeListCommand::Jump(2)),
        Some(QuakeListEffect::SelectTab(NativeTabId::for_tests(3)))
    );
    assert_eq!(fixture.command(QuakeListCommand::Jump(7)), None);
}

#[test]
fn killing_asks_first_and_escape_keeps_the_session() {
    let mut fixture = Fixture::new();
    fixture.command(QuakeListCommand::Toggle);
    fixture.command(QuakeListCommand::Down);
    assert_eq!(fixture.command(QuakeListCommand::Kill), None);
    let list = fixture.view().unwrap();
    assert!(
        list.notice.as_deref().unwrap().contains("atlas"),
        "{list:?}"
    );
    assert_eq!(list.footer[0].label, "kill");
    assert_eq!(fixture.command(QuakeListCommand::Close), None);
    assert!(fixture.view().unwrap().notice.is_none(), "Esc keeps it");
    assert!(fixture.view().is_some(), "and leaves the list open");

    fixture.command(QuakeListCommand::Kill);
    assert_eq!(
        fixture.command(QuakeListCommand::Activate),
        Some(QuakeListEffect::Kill(local("atlas")))
    );
    assert!(fixture.view().unwrap().notice.is_none());
    assert_eq!(
        selected_row(&fixture).section,
        QuakeSection::Sessions(Machine::Remote {
            host: host("laptop"),
            offline: false,
        }),
        "the selection moves to the session after the killed one"
    );

    let running = fixture
        .view()
        .unwrap()
        .rows
        .iter()
        .position(|row| row.title == "quake-1")
        .unwrap();
    fixture.command(QuakeListCommand::Select(running));
    fixture.command(QuakeListCommand::Kill);
    assert_eq!(
        fixture.command(QuakeListCommand::Activate),
        Some(QuakeListEffect::Kill(local("quake-1"))),
        "a session the quake does not show can be killed too"
    );
    let new = fixture
        .view()
        .unwrap()
        .rows
        .iter()
        .position(|row| row.title == "New session")
        .unwrap();
    fixture.command(QuakeListCommand::Select(new));
    fixture.command(QuakeListCommand::Kill);
    assert!(fixture.view().unwrap().notice.is_none(), "nothing to kill");
}

#[test]
fn an_empty_quake_pins_its_list_open() {
    let mut fixture = Fixture::new();
    fixture.sessions.clear();
    let list = fixture.view().unwrap();
    assert!(list.pinned);
    assert!(
        list.footer
            .iter()
            .all(|hint| hint.keys != "1–9" && hint.keys != "Esc"),
        "{:?}",
        list.footer
    );
    assert_eq!(list.selected_row().unwrap().title, "New shell in Atlas");
    assert_eq!(list.selected_row().unwrap().verb, "Start");
    fixture.command(QuakeListCommand::Close);
    fixture.command(QuakeListCommand::Toggle);
    assert!(fixture.view().is_some());
}

#[test]
fn an_away_hosts_tucked_tabs_take_one_row_that_lists_them() {
    let fixture = Fixture::new();
    let mut context = context(
        &fixture.catalog,
        &fixture.sessions[..2],
        0,
        &fixture.scratch,
        false,
        &fixture.opened_in,
    );
    context.shelves = vec![AwayHostTabs {
        host: host("rig"),
        tab_count: 2,
    }];
    let mut list = QuakeList::default();
    list.command(QuakeListCommand::Toggle, &context);

    let view = list.view(&context).unwrap();
    let row = view
        .rows
        .iter()
        .position(|row| row.key == QuakeRowKey::AwayHost(host("rig")))
        .unwrap();
    assert_eq!(row, 3, "after the quake's sessions");
    assert_eq!(view.rows[row].title, "2 tabs put away");
    assert_eq!(
        view.rows[row].section,
        QuakeSection::Sessions(Machine::Remote {
            host: host("rig"),
            offline: true
        })
    );
    assert_eq!(view.rows[row].shortcut, None);

    list.command(QuakeListCommand::Select(row), &context);
    assert_eq!(
        list.command(QuakeListCommand::Activate, &context),
        Some(QuakeListEffect::ShowHostTabs(host("rig")))
    );
}

#[test]
fn a_hosts_header_says_asleep_or_off_only_while_the_host_is_away() {
    let section = |offline| {
        QuakeSection::Sessions(Machine::Remote {
            host: host("rig"),
            offline,
        })
    };
    let away = [host("rig")];
    assert_eq!(section(true).title("desk", &away), "rig, asleep or off");
    assert_eq!(section(true).title("desk", &[]), "rig, not answering");
    assert_eq!(section(false).title("desk", &[]), "rig");
    assert_eq!(
        QuakeSection::Sessions(Machine::Local).title("desk", &away),
        "desk"
    );

    // The view names the hosts its catalog holds as asleep or off, and no other silent host.
    let mut fixture = Fixture::new();
    fixture.command(QuakeListCommand::Toggle);
    assert_eq!(fixture.view().unwrap().away_hosts, []);
    for state in &mut fixture.catalog.remote_hosts {
        if let RemoteHostListing::Unreachable { cause, .. } = &mut state.listing {
            *cause = mimux_models::RemoteHostUnavailableCause::AsleepOrOff;
        }
    }
    assert_eq!(fixture.view().unwrap().away_hosts, [host("rig")]);
}
