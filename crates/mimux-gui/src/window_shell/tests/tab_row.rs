//! The tab row's labels, and stepping through, closing, and moving its tabs.

use mimux_application::ghostty::move_desktop_tabs::MoveDesktopTabs;
use mimux_models::{agents::AgentsSnapshot, ghostty::config::keybind::CloseTabMode};
use mimux_wire::terminal::{AttachedTerminal, SessionCompanion};

use super::*;
use crate::tab_terminal::TabTerminalEnd;

#[test]
fn a_tab_marks_and_frames_its_scratch_until_its_session_shows_again_or_its_terminal_ends() {
    let mut window = window_with_tabs(&["alpha", "beta"]);
    let (alpha, beta) = (window.session("alpha"), window.session("beta"));
    let scratch = |window: &Window| -> Vec<bool> {
        window
            .shell
            .tab_row()
            .iter()
            .map(|entry| {
                assert_eq!(
                    window.shell.shown_companion(entry.id) == Some(SessionCompanion::Scratch),
                    entry.scratch,
                    "the terminal's frame follows the tab's pill"
                );
                entry.scratch
            })
            .collect()
    };
    assert_eq!(scratch(&window), [false, false]);

    window
        .shell
        .terminal_notice(TerminalNotice::Attached(alpha, AttachedTerminal::SCRATCH));
    assert_eq!(scratch(&window), [true, false]);
    window
        .shell
        .terminal_notice(TerminalNotice::Attached(alpha, AttachedTerminal::Session));
    assert_eq!(scratch(&window), [false, false]);

    window
        .shell
        .terminal_notice(TerminalNotice::Attached(beta, AttachedTerminal::SCRATCH));
    window
        .shell
        .terminal_notice(TerminalNotice::Finished(beta, TabTerminalEnd::SessionEnded));
    assert_eq!(scratch(&window), [false, false]);
}

#[test]
fn the_shown_terminals_session_is_the_scratch_while_the_shown_tab_shows_it() {
    let mut window = window_with_tabs(&["alpha", "beta"]);
    let (alpha, beta) = (window.session("alpha"), window.session("beta"));
    let shown = |window: &Window| window.shell.shown_terminal_session();
    assert_eq!(shown(&window), Some((alpha, local("alpha"))));

    window
        .shell
        .terminal_notice(TerminalNotice::Attached(alpha, AttachedTerminal::SCRATCH));
    assert_eq!(shown(&window), Some((alpha, local("scratch-alpha"))));
    window.shell.select(beta);
    assert_eq!(shown(&window), Some((beta, local("beta"))));
    window.shell.select(alpha);
    window
        .shell
        .terminal_notice(TerminalNotice::Attached(alpha, AttachedTerminal::Session));
    assert_eq!(shown(&window), Some((alpha, local("alpha"))));
}

#[test]
fn open_tabs_follow_their_project_appearance_in_the_latest_catalog() {
    let mut window = window(None, WindowCapabilities::MAIN);
    let atlas = local("atlas");
    let update = NativeTabUpdate {
        close: Vec::new(),
        create: vec![session_tab("atlas", Some("ATL"))],
        order: vec!["1:atlas".to_owned()],
    };
    window.render(|reply| RenderRequest::UpdateTabs(update, reply));
    assert_eq!(window.row(), ["atlas"]);

    let rocket = ProjectAppearance::default()
        .with_icon(ProjectIcon::try_new("rocket".to_owned()).unwrap())
        .with_terminal_tab_title(ProjectTerminalTabTitle::IconProjectName);
    let mut catalog = TerminalCatalog {
        profiles: Vec::new(),
        sessions: vec![TerminalCatalogSession {
            project: project_id("ATL"),
            project_name: ProjectName::try_new("Atlas".to_owned()).unwrap(),
            session: atlas,
            appearance: rocket.clone(),
            live: true,
            in_profile: true,
            host_offer: false,
        }],
        remote_hosts: Vec::new(),
    };
    window.shell.handle(ShellCommand::Catalog(catalog.clone()));

    assert_eq!(window.row(), ["Atlas"]);
    let project = window.shell.tab_row()[0].project.clone().unwrap();
    assert_eq!(project.appearance, rocket);

    let flame =
        ProjectAppearance::default().with_icon(ProjectIcon::try_new("flame".to_owned()).unwrap());
    let quill = local("quill");
    catalog.sessions.push(TerminalCatalogSession {
        project: project_id("QUI"),
        project_name: ProjectName::try_new("Quill".to_owned()).unwrap(),
        session: quill,
        appearance: flame.clone(),
        live: true,
        in_profile: false,
        host_offer: false,
    });
    window.shell.handle(ShellCommand::Catalog(catalog));
    window.shell.handle(ShellCommand::Agents(AgentsSnapshot {
        local: AgentStatuses::try_new(vec![
            agent_status("atlas"),
            agent_status("quill"),
            agent_status("lumen"),
        ])
        .unwrap(),
        remote_hosts: Vec::new(),
    }));
    let panel = window.shell.agents_panel(
        AgentTime::from_unix_micros(0),
        &mimux_wire::usage_display::UsageDisplayChoices::default(),
    );
    let appearance = |session: &str| {
        panel
            .rows()
            .find(|row| row.session.key() == session)
            .map(|row| row.project.clone())
    };
    assert_eq!(
        appearance("atlas"),
        Some(project.appearance),
        "an agent takes its tab's project"
    );
    assert_eq!(
        appearance("quill"),
        Some(flame),
        "an agent without a tab takes the catalog's project"
    );
    assert_eq!(appearance("lumen"), Some(ProjectAppearance::default()));
}

#[test]
fn stepping_wraps_around_the_row_and_reports_only_a_changed_selection() {
    let mut window = window_with_tabs(&["alpha", "beta", "gamma"]);
    assert!(window.shell.step_tab(TabStep::Previous));
    assert_eq!(window.row(), ["alpha", "beta", "*gamma"]);
    assert!(window.shell.step_tab(TabStep::Next));
    assert_eq!(window.row(), ["*alpha", "beta", "gamma"]);
    assert!(window.shell.step_tab(TabStep::Next));
    assert_eq!(window.row(), ["alpha", "*beta", "gamma"]);

    let mut window = window_with_tabs(&["alpha"]);
    assert!(!window.shell.step_tab(TabStep::Next));
    assert!(!window.shell.step_tab(TabStep::Previous));
    assert_eq!(window.row(), ["*alpha"]);
}

#[test]
fn swiping_stops_at_the_row_s_ends() {
    let mut window = window_with_tabs(&["alpha", "beta", "gamma"]);
    assert!(!window.shell.swipe_tab(TabStep::Previous));
    assert_eq!(window.row(), ["*alpha", "beta", "gamma"]);
    assert!(window.shell.swipe_tab(TabStep::Next));
    assert_eq!(window.row(), ["alpha", "*beta", "gamma"]);
    assert!(window.shell.swipe_tab(TabStep::Next));
    assert!(!window.shell.swipe_tab(TabStep::Next));
    assert_eq!(window.row(), ["alpha", "beta", "*gamma"]);
    assert!(window.shell.swipe_tab(TabStep::Previous));
    assert_eq!(window.row(), ["alpha", "*beta", "gamma"]);
}

#[test]
fn stepping_from_the_palette_shows_the_first_or_last_tab_and_dismisses_it() {
    let mut window = window_with_tabs(&["alpha", "beta", "gamma"]);
    window.shell.request_picker();
    window.render(RenderRequest::CreatePickerTab);
    assert!(window.shell.palette_shown());
    assert!(window.shell.step_tab(TabStep::Previous));
    assert!(!window.shell.palette_shown());
    assert_eq!(window.row(), ["alpha", "beta", "*gamma"]);
}

#[test]
fn going_to_a_position_past_the_last_tab_shows_the_last_and_zero_shows_none() {
    let mut window = window_with_tabs(&["alpha", "beta", "gamma"]);
    assert!(window.shell.goto_tab(2));
    assert_eq!(window.row(), ["alpha", "*beta", "gamma"]);
    assert!(!window.shell.goto_tab(2));
    assert!(window.shell.goto_tab(8));
    assert_eq!(window.row(), ["alpha", "beta", "*gamma"]);
    assert!(!window.shell.goto_tab(usize::MAX));
    assert!(!window.shell.goto_tab(0));
    assert_eq!(window.row(), ["alpha", "beta", "*gamma"]);
}

#[test]
fn closing_this_other_or_right_tabs_closes_them_as_the_user_did() {
    let mut window = window_with_tabs(&["alpha", "beta", "gamma", "delta"]);
    let beta = window.session("beta");
    window.shell.select(beta);
    assert!(window.shell.close_tabs(CloseTabMode::Right));
    assert_eq!(window.row(), ["alpha", "*beta"]);
    assert_eq!(window.closes_reported(), 2);
    assert!(!window.shell.close_tabs(CloseTabMode::Right));

    assert!(window.shell.close_tabs(CloseTabMode::Other));
    assert_eq!(window.row(), ["*beta"]);
    assert_eq!(window.closes_reported(), 1);
    assert!(!window.shell.close_tabs(CloseTabMode::Other));

    let mut window = window_with_tabs(&["alpha", "beta"]);
    assert!(window.shell.close_tabs(CloseTabMode::This));
    assert_eq!(window.row(), ["*beta"]);
    assert_eq!(window.closes_reported(), 1);
}

#[test]
fn closing_this_tab_while_the_palette_shows_dismisses_the_palette_and_closes_no_tab() {
    let mut window = window_with_tabs(&["alpha", "beta"]);
    window.shell.request_picker();
    window.render(RenderRequest::CreatePickerTab);
    assert!(window.shell.palette_shown());
    assert!(window.shell.close_tabs(CloseTabMode::This));
    assert!(!window.shell.palette_shown());
    assert_eq!(window.row(), ["*alpha", "beta"]);
    assert_eq!(window.closes_reported(), 0);
}

#[test]
fn moving_the_shown_tab_reorders_its_projects_run_and_asks_the_desktop_to_save_it() {
    let mut window = window(None, WindowCapabilities::MAIN);
    let names = ["alpha", "beta", "gamma", "solo", "scratch"];
    let update = NativeTabUpdate {
        close: Vec::new(),
        create: vec![
            session_tab("alpha", Some("ATL")),
            session_tab("beta", Some("ATL")),
            session_tab("gamma", Some("ATL")),
            session_tab("solo", Some("SOL")),
            session_tab("scratch", None),
        ],
        order: names.iter().map(|name| format!("1:{name}")).collect(),
    };
    window.render(|reply| RenderRequest::UpdateTabs(update, reply));
    let picker = window.shell.tabs().picker().unwrap();
    window.render(|reply| RenderRequest::CloseTab(picker.get(), reply));
    let alpha = window.session("alpha");
    window.shell.select(alpha);
    while window.events.try_recv().is_ok() {}

    assert!(window.shell.move_shown_tab(1));
    assert_eq!(window.row(), ["beta", "*alpha", "gamma", "solo", "scratch"]);
    let saved: Vec<_> = std::iter::from_fn(|| window.events.try_recv().ok())
        .filter_map(|event| match event {
            ShellEvent::MoveTabs(drop) => Some(drop),
            _ => None,
        })
        .collect();
    assert_eq!(
        saved,
        [MoveDesktopTabs::Tabs {
            project: project_id("ATL"),
            sessions: vec![local("beta"), local("alpha"), local("gamma")],
        }]
    );
    assert!(window.shell.move_shown_tab(-2));
    assert_eq!(window.row(), ["beta", "gamma", "*alpha", "solo", "scratch"]);
    // Past the end of its project's tabs, the tab wraps to their start.
    assert!(window.shell.move_shown_tab(1));
    assert_eq!(window.row(), ["*alpha", "beta", "gamma", "solo", "scratch"]);

    for alone in ["solo", "scratch"] {
        let id = window.session(alone);
        window.shell.select(id);
        while window.events.try_recv().is_ok() {}
        assert!(!window.shell.move_shown_tab(1), "{alone}");
        assert!(!window.shell.move_shown_tab(-1), "{alone}");
        assert!(window.events.try_recv().is_err(), "{alone}");
    }
    assert_eq!(window.row(), ["alpha", "beta", "gamma", "solo", "*scratch"]);
}
