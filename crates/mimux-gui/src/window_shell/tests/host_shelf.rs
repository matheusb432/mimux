//! Tabs on a host that is asleep or off: leaving the tab row for the host's shelf, the tab keys
//! that count only the tabs shown, where the window shows instead, and what the card offers and
//! asks of the server.

use mimux_application::ghostty::{
    move_desktop_tabs::MoveDesktopTabs,
    ports::{NativeSessionTab, NativeTabProject},
};
use mimux_models::{
    RemoteHostConnection, RemoteHostListing, RemoteHostSessions, RemoteHostUnavailableCause,
    ghostty::config::keybind::CloseTabMode,
};

use super::*;
use crate::{
    test_fixtures::{host, remote},
    window_shell::{
        host_wake::{HostWake, HostWakeOffer},
        palette::{PalettePage, RowKey},
    },
};

const ASLEEP: RemoteHostUnavailableCause = RemoteHostUnavailableCause::AsleepOrOff;

fn cove() -> NativeTabProject {
    NativeTabProject {
        id: project_id("COV"),
        name: ProjectName::try_new("Cove".to_owned()).unwrap(),
        appearance: ProjectAppearance::default(),
    }
}

/// A tab named as the desktop names them, `host:session` on a host, in Cove when `in_cove`.
fn tab(name: &str, in_cove: bool) -> NativeSessionTab {
    let session = match name.split_once(':') {
        Some((host_name, session)) => remote(host_name, session),
        None => local(name),
    };
    NativeSessionTab {
        key: format!("1:{name}"),
        title: session.name().to_string(),
        session,
        project: in_cove.then(cove),
    }
}

/// The catalog while `tower` answers, or does not for `cause`, listing Cove's session on this
/// machine, which runs when `cove_runs_here`.
fn catalog(cause: Option<RemoteHostUnavailableCause>, cove_runs_here: bool) -> TerminalCatalog {
    TerminalCatalog {
        profiles: Vec::new(),
        sessions: vec![TerminalCatalogSession {
            project: project_id("COV"),
            project_name: ProjectName::try_new("Cove".to_owned()).unwrap(),
            session: local("cove"),
            appearance: ProjectAppearance::default(),
            live: cove_runs_here,
            in_profile: true,
            host_offer: false,
        }],
        remote_hosts: vec![RemoteHostSessions {
            host: host("tower"),
            listing: cause.map_or_else(
                || RemoteHostListing::Running(Vec::new()),
                |cause| RemoteHostListing::Unreachable {
                    cause,
                    reason: "ssh: connect to host tower: Connection timed out".to_owned(),
                    last_known_sessions: Vec::new(),
                },
            ),
            connection: RemoteHostConnection::default(),
            wake: mimux_models::RemoteHostWake::default(),
            wakeable_hosts: Vec::new(),
        }],
    }
}

/// A window showing `tabs` in place of its startup picker, the first one shown, while `tower`
/// answers.
fn window_showing(tabs: &[NativeSessionTab]) -> Window {
    let mut window = window(None, WindowCapabilities::MAIN);
    window
        .shell
        .handle(ShellCommand::Catalog(catalog(None, false)));
    restore(&mut window, tabs);
    window
}

fn restore(window: &mut Window, tabs: &[NativeSessionTab]) {
    let update = NativeTabUpdate {
        close: Vec::new(),
        order: tabs.iter().map(|tab| tab.key.clone()).collect(),
        create: tabs.to_vec(),
    };
    window.render(|reply| RenderRequest::UpdateTabs(update, reply));
    let picker = window.shell.tabs().picker().unwrap();
    window.render(|reply| RenderRequest::CloseTab(picker.get(), reply));
}

impl Window {
    fn tower(&mut self, cause: Option<RemoteHostUnavailableCause>) {
        self.shell
            .handle(ShellCommand::Catalog(catalog(cause, false)));
    }

    /// Each shelf as its host and how many tabs it holds.
    fn shelves(&self) -> Vec<(String, usize)> {
        self.shell
            .host_shelves()
            .into_iter()
            .map(|shelf| (shelf.host().to_string(), shelf.tabs.len()))
            .collect()
    }
}

fn four_tabs() -> [NativeSessionTab; 4] {
    [
        tab("alpha", false),
        tab("tower:cove", true),
        tab("tower:notes", false),
        tab("beta", false),
    ]
}

#[test]
fn an_away_hosts_tabs_leave_the_row_for_its_shelf_and_return_in_place_when_it_answers() {
    let mut window = window_showing(&four_tabs());
    assert_eq!(window.row(), ["*alpha", "cove", "notes", "beta"]);
    assert_eq!(window.shelves(), []);

    for cause in [
        ASLEEP,
        RemoteHostUnavailableCause::WentToSleep {
            reason: mimux_models::RemoteHostSleepReason::Idle,
        },
        RemoteHostUnavailableCause::ShutDown {
            kind: mimux_models::RemoteHostShutdownKind::PowerOff,
        },
    ] {
        window.tower(Some(cause));
        assert_eq!(window.row(), ["*alpha", "beta"], "{cause:?}");
        assert_eq!(window.shelves(), [("tower".to_owned(), 2)], "{cause:?}");
    }

    // Network trouble and a stopped Mimux keep the tabs in the row.
    for cause in [
        RemoteHostUnavailableCause::NotAnswering,
        RemoteHostUnavailableCause::MimuxNotAnswering,
        RemoteHostUnavailableCause::NetworkUnreachable,
    ] {
        window.tower(Some(cause));
        assert_eq!(
            window.row(),
            ["*alpha", "cove", "notes", "beta"],
            "{cause:?}"
        );
        assert_eq!(window.shelves(), [], "{cause:?}");
    }

    window.tower(Some(ASLEEP));
    window.tower(None);
    assert_eq!(window.row(), ["*alpha", "cove", "notes", "beta"]);
    assert_eq!(window.shell.tabs().sessions().len(), 4);
}

#[test]
fn tab_keys_count_only_the_tabs_the_row_shows() {
    let mut window = window_showing(&four_tabs());
    window.tower(Some(ASLEEP));

    assert!(window.shell.step_tab(TabStep::Next));
    assert_eq!(window.row(), ["alpha", "*beta"]);
    assert!(window.shell.step_tab(TabStep::Next), "the row wraps");
    assert_eq!(window.row(), ["*alpha", "beta"]);
    assert!(window.shell.goto_tab(2));
    assert_eq!(window.row(), ["alpha", "*beta"]);

    assert!(window.shell.close_tabs(CloseTabMode::Other));
    assert_eq!(window.row(), ["*beta"]);
    assert_eq!(
        window.shelves(),
        [("tower".to_owned(), 2)],
        "closing the other tabs keeps those the row does not show"
    );
}

#[test]
fn the_shown_tab_moves_past_tucked_tabs_of_its_project() {
    let mut window = window_showing(&[
        tab("cove", true),
        tab("tower:cove", true),
        tab("cove-2", true),
    ]);
    window.tower(Some(ASLEEP));
    assert_eq!(window.row(), ["*cove", "cove-2"]);
    while window.events.try_recv().is_ok() {}

    assert!(window.shell.move_shown_tab(1));

    assert_eq!(window.row(), ["cove-2", "*cove"]);
    assert_eq!(
        window.events.try_recv().ok(),
        Some(ShellEvent::MoveTabs(MoveDesktopTabs::Tabs {
            project: project_id("COV"),
            sessions: vec![local("cove-2"), local("cove")],
        }))
    );
    window.tower(None);
    assert_eq!(window.row(), ["cove-2", "cove", "*cove"]);
}

#[test]
fn a_window_without_focus_moves_off_a_tab_whose_host_goes_away_and_a_focused_one_keeps_it() {
    let mut window = window_showing(&four_tabs());
    let (cove, beta) = (window.session("cove"), window.session("beta"));
    window.shell.select(cove);

    window.tower(Some(ASLEEP));
    assert_eq!(
        window.row(),
        ["*alpha", "beta"],
        "the nearest tab the row shows takes its place"
    );

    window.tower(None);
    window.shell.select(cove);
    window.shell.set_window_focused(true);
    window.tower(Some(ASLEEP));
    assert_eq!(
        window.row(),
        ["alpha", "*cove", "beta"],
        "its owner may be reading it"
    );
    assert_eq!(window.shelves(), [("tower".to_owned(), 1)]);

    window.shell.select(beta);
    assert_eq!(window.row(), ["alpha", "*beta"]);
    assert_eq!(window.shelves(), [("tower".to_owned(), 2)]);

    window.tower(None);
    assert_eq!(
        window.row(),
        ["alpha", "cove", "notes", "*beta"],
        "a host that answers again moves no selection"
    );
}

#[test]
fn a_launch_and_a_closed_tab_do_not_land_on_a_tucked_tab() {
    let mut launched = window(None, WindowCapabilities::QUAKE);
    launched
        .shell
        .handle(ShellCommand::Catalog(catalog(Some(ASLEEP), false)));
    launched.shell.open_launch_tabs(LaunchTabs {
        tabs: four_tabs().to_vec(),
        shown: Some(remote("tower", "notes")),
    });
    assert_eq!(
        launched.shell.tabs().shown_in_row(),
        Some(launched.session("beta"))
    );

    let mut restored = window(None, WindowCapabilities::MAIN);
    restored
        .shell
        .handle(ShellCommand::Catalog(catalog(Some(ASLEEP), false)));
    restore(
        &mut restored,
        &[
            tab("tower:cove", true),
            tab("alpha", false),
            tab("beta", false),
        ],
    );
    assert_eq!(restored.row(), ["*alpha", "beta"]);

    restored.shell.close_by_user(restored.session("alpha"));
    assert_eq!(restored.row(), ["*beta"]);
}

#[test]
fn the_shelfs_palette_lists_its_tabs_and_shows_the_one_chosen_with_its_card() {
    let mut window = window_showing(&four_tabs());
    window.tower(Some(ASLEEP));
    while window.events.try_recv().is_ok() {}

    window.shell.show_host_tabs(host("tower"));
    assert_eq!(window.events.try_recv().ok(), Some(ShellEvent::NewTab));
    window.render(RenderRequest::CreatePickerTab);

    let view = window.shell.palette_view().unwrap();
    assert_eq!(view.page, PalettePage::Hosts);
    assert_eq!(view.text, "tower");
    let rows: Vec<_> = view
        .rows
        .iter()
        .map(|row| {
            (
                row.section.title(),
                row.title.text.as_str(),
                row.verb.as_str(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            ("Hosts", "tower", "Retry"),
            ("Tabs on hosts asleep or off", "cove", "Show tab"),
            ("Tabs on hosts asleep or off", "notes", "Show tab"),
        ]
    );
    assert_eq!(
        view.selected_row().map(|row| &row.key),
        Some(&RowKey::Session(remote("tower", "cove")))
    );

    window.shell.palette_command(PaletteCommand::Activate);
    assert!(!window.shell.palette_shown());
    assert_eq!(
        window.row(),
        ["alpha", "*cove", "beta"],
        "a tab chosen on purpose stays shown while its host is away"
    );
    assert_eq!(window.shelves(), [("tower".to_owned(), 1)]);
}

#[test]
fn a_tab_on_an_away_host_reads_why_from_the_servers_listing() {
    let mut window = window_showing(&four_tabs());
    let (alpha, cove) = (window.session("alpha"), window.session("cove"));
    assert_eq!(window.shell.tab_host_away(cove), None, "tower answers");

    window.tower(Some(ASLEEP));
    assert_eq!(
        window
            .shell
            .tab_host_away(cove)
            .map(|unavailable| unavailable.cause()),
        Some(ASLEEP)
    );
    assert_eq!(window.shell.tab_host_away(alpha), None, "alpha runs here");

    window.tower(Some(RemoteHostUnavailableCause::NetworkUnreachable));
    assert_eq!(
        window.shell.tab_host_away(cove),
        None,
        "a host the network cuts off is not away"
    );
}

#[test]
fn an_away_tabs_card_offers_its_project_on_this_machine() {
    let mut window = window_showing(&four_tabs());
    let (cove, notes) = (window.session("cove"), window.session("notes"));
    let label = |window: &Window, id| {
        window
            .shell
            .project_here_offer(id)
            .map(|offer| offer.label("gus"))
    };
    assert_eq!(label(&window, cove), None, "tower answers");

    window.tower(Some(ASLEEP));
    assert_eq!(label(&window, cove).as_deref(), Some("Start Cove on gus"));
    assert_eq!(label(&window, notes), None, "notes is in no project");
    window
        .shell
        .handle(ShellCommand::Catalog(catalog(Some(ASLEEP), true)));
    assert_eq!(label(&window, cove).as_deref(), Some("Open Cove on gus"));
    window.shell.handle(ShellCommand::Catalog(catalog(
        Some(RemoteHostUnavailableCause::NetworkUnreachable),
        true,
    )));
    assert_eq!(label(&window, cove), None, "only an away host offers it");

    window.tower(Some(ASLEEP));
    while window.events.try_recv().is_ok() {}
    window.shell.open_project_here(cove);
    assert_eq!(
        window.events.try_recv().ok(),
        Some(ShellEvent::Open(OpenDesktopSession::new(local("cove"))))
    );
}

#[test]
fn the_offer_shows_the_projects_tab_on_this_machine_when_the_window_has_one() {
    let mut window = window_showing(&[
        tab("alpha", false),
        tab("tower:cove", true),
        tab("cove", true),
    ]);
    window.tower(Some(ASLEEP));
    let away = window
        .shell
        .tabs()
        .sessions()
        .iter()
        .find(|tab| tab.session().host().is_some())
        .unwrap()
        .id();

    window.shell.open_project_here(away);

    assert_eq!(window.row(), ["alpha", "*cove"]);
}

/// The catalog while `tower` is asleep, which this computer's Mimux lists as `wake`.
fn asleep_with(wake: mimux_models::RemoteHostWake) -> TerminalCatalog {
    let mut catalog = catalog(Some(ASLEEP), false);
    catalog.remote_hosts[0].wake = wake;
    catalog
}

/// The verb and detail of `tower`'s row on the shown palette's Hosts page.
fn tower_row(window: &Window) -> (String, String) {
    let view = window.shell.palette_view().unwrap();
    let row = view
        .rows
        .iter()
        .find(|row| row.key == RowKey::Host(host("tower")))
        .unwrap();
    (row.verb.clone(), row.detail.text.clone())
}

#[test]
fn the_hosts_page_wakes_a_host_this_computer_can_wake_and_says_how_the_wake_goes() {
    let mut window = window_showing(&four_tabs());
    window.shell.handle(ShellCommand::Catalog(asleep_with(
        mimux_models::RemoteHostWake::Ready,
    )));
    while window.events.try_recv().is_ok() {}
    window.shell.show_host_tabs(host("tower"));
    assert_eq!(window.events.try_recv().ok(), Some(ShellEvent::NewTab));
    window.render(RenderRequest::CreatePickerTab);
    assert_eq!(tower_row(&window).0, "Wake");

    window.shell.palette_command(PaletteCommand::First);
    window.shell.palette_command(PaletteCommand::Activate);
    assert_eq!(
        window.events.try_recv().ok(),
        Some(ShellEvent::WakeHost(host("tower")))
    );

    window.shell.handle(ShellCommand::HostWakes(vec![HostWake {
        host: host("tower"),
        progress: mimux_models::RemoteHostWakeProgress::Waiting {
            sent_at: mimux_models::RemoteHostTime::from_unix_millis(
                jiff::Timestamp::now().as_millisecond(),
            ),
        },
    }]));
    let (verb, detail) = tower_row(&window);
    assert_eq!(verb, "Waking…");
    assert!(
        detail.ends_with(" · Waking tower… usually about 30 s"),
        "{detail}"
    );
    window.shell.palette_command(PaletteCommand::Activate);
    assert_eq!(
        window.events.try_recv().ok(),
        None,
        "a wake under way is not asked for again"
    );
}

#[test]
fn an_unavailable_tabs_card_offers_wake_or_says_why_this_computer_cannot_wake_its_host() {
    let mut window = window_showing(&four_tabs());
    let cove = window.session("cove");
    assert_eq!(
        window.shell.tab_host_wake_offer(cove),
        None,
        "tower answers"
    );

    window.shell.handle(ShellCommand::Catalog(asleep_with(
        mimux_models::RemoteHostWake::Ready,
    )));
    assert_eq!(
        window.shell.tab_host_wake_offer(cove),
        Some((host("tower"), HostWakeOffer::Wake { last: None }))
    );
    while window.events.try_recv().is_ok() {}
    window.shell.wake_tab_host(cove);
    assert_eq!(
        window.events.try_recv().ok(),
        Some(ShellEvent::WakeHost(host("tower")))
    );

    window.shell.handle(ShellCommand::Catalog(asleep_with(
        mimux_models::RemoteHostWake::Refused(mimux_models::RemoteHostWakeRefusal::OtherNetwork),
    )));
    assert_eq!(
        window.shell.tab_host_wake_offer(cove),
        Some((
            host("tower"),
            HostWakeOffer::Refused(
                "This computer isn't on tower's home network, so it can't wake it.".to_owned()
            )
        ))
    );
    window.shell.wake_tab_host(cove);
    assert_eq!(window.events.try_recv().ok(), None);

    let mut quake = super::window(None, WindowCapabilities::QUAKE);
    quake.shell.handle(ShellCommand::Catalog(asleep_with(
        mimux_models::RemoteHostWake::Ready,
    )));
    assert_eq!(
        quake.shell.host_wake_offer(&host("tower")),
        Some(HostWakeOffer::Wake { last: None }),
        "the quake wakes hosts as the session window does"
    );
    let mut ask = super::window(None, WindowCapabilities::ASK);
    ask.shell.handle(ShellCommand::Catalog(asleep_with(
        mimux_models::RemoteHostWake::Ready,
    )));
    assert_eq!(
        ask.shell.host_wake_offer(&host("tower")),
        None,
        "a window whose task wakes no host offers no Wake"
    );
}

#[test]
fn retrying_a_tab_on_another_host_has_the_server_try_the_hosts_and_one_here_does_not() {
    let mut window = window_showing(&four_tabs());
    while window.events.try_recv().is_ok() {}
    let alpha = window.session("alpha");
    window.shell.retry(alpha);
    assert_eq!(
        window.events.try_recv().ok(),
        None,
        "a tab on this machine needs no host tried"
    );
    let cove = window.session("cove");
    window.shell.retry(cove);
    assert_eq!(
        window.events.try_recv().ok(),
        Some(ShellEvent::TryRemoteHosts)
    );
}
