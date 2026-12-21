//! The Sessions page's session rows: their order, search, selection, and what Enter, kill, close,
//! and Esc do on them.

use super::*;

#[test]
fn rows_split_existing_sessions_from_new_ones_and_name_their_host_and_enter_action() {
    let mut fixture = Fixture::new();
    fixture.tabs = vec![(tab(7), local("alpha"), false)];

    assert_eq!(
        fixture.rows(),
        [
            "Sessions: alpha -> Switch to tab",
            "Sessions: alpha (notebook) -> Attach",
            "Sessions: beta-1 -> Attach",
            "Start new: New alpha-1 -> Start session",
            "Start new: New alpha-1 (notebook) -> Start on notebook",
            "Start new: New beta -> Start session",
            "Start new: New beta-2 -> Start session",
            "Start new: New beta (notebook) -> Start on notebook",
            "Start new: New gamma -> Add & open",
            "Start new: New gamma-1 -> Add & open",
            "Start new: New gamma (notebook) -> Add & open",
        ]
    );
    let view = fixture.view();
    assert_eq!(view.rows.iter().filter(|row| row.dimmed).count(), 3);
    assert_eq!(view.rows[0].tab, Some(tab(7)));
    assert_eq!(view.rows[0].detail.text, "Open tab · alpha project");
}

/// `mux` and `pwf` make up the profile; this machine runs `mux`, `mux-1`, `mux-2`, and `pwf`, and
/// the window holds tabs for `mux`, `mux-1`, and `pwf`.
fn new_tab_fixture() -> Fixture {
    let mut fixture = Fixture::new();
    fixture.catalog = TerminalCatalog::from_sources(
        ProfileId::try_new(1).unwrap(),
        vec![profile(1, "Work", &["MUX", "PWF"])],
        &[project("MUX", "mux"), project("PWF", "pwf")],
        &["mux", "mux-1", "mux-2", "pwf"].map(session_name),
        Vec::new(),
        &[],
    );
    fixture.tabs = ["mux", "mux-1", "pwf"]
        .into_iter()
        .zip(1..)
        .map(|(name, id)| (tab(id), local(name), false))
        .collect();
    fixture
}

#[test]
fn new_tab_lists_only_sessions_without_a_tab_and_selects_the_shown_projects_next_one() {
    let mut fixture = new_tab_fixture();
    fixture.shown = Some(local("pwf"));
    assert_eq!(
        fixture.open(PalettePage::Sessions, SessionsScope::WithoutTab),
        None
    );

    assert_eq!(
        fixture.rows(),
        [
            "Sessions: mux-2 -> Attach",
            "Start new: New mux-3 -> Start session",
            "Start new: New pwf-1 -> Start session",
        ]
    );
    assert_eq!(fixture.selected().as_deref(), Some("New pwf-1"));
    assert_eq!(fixture.view().scope, "Sessions to open in a new tab");

    fixture.search("mux-2");
    assert_eq!(fixture.selected().as_deref(), Some("mux-2"));
    fixture.search("");
    assert_eq!(fixture.selected().as_deref(), Some("New pwf-1"));

    fixture.shown = Some(local("mux-1"));
    assert_eq!(
        fixture.open(PalettePage::Sessions, SessionsScope::WithoutTab),
        None
    );
    assert_eq!(fixture.selected().as_deref(), Some("mux-2"));
}

#[test]
fn every_session_lists_open_tabs_first() {
    let mut fixture = new_tab_fixture();
    fixture.shown = Some(local("pwf"));
    assert_eq!(
        fixture.open(PalettePage::Sessions, SessionsScope::Every),
        None
    );

    assert_eq!(
        fixture.rows(),
        [
            "Sessions: mux -> Switch to tab",
            "Sessions: mux-1 -> Switch to tab",
            "Sessions: mux-2 -> Attach",
            "Sessions: pwf -> Switch to tab",
            "Start new: New mux-3 -> Start session",
            "Start new: New pwf-1 -> Start session",
        ]
    );
    assert_eq!(fixture.selected().as_deref(), Some("mux"));
}

#[test]
fn a_window_with_its_own_sessions_opens_every_projects_sessions_alike() {
    let mut fixture = Fixture::new();
    fixture.profile_bound = false;
    fixture.search("gamma");

    let view = fixture.view();
    let row = view.selected_row().unwrap();
    assert_eq!(row.title.text, "New gamma");
    assert_eq!(row.verb, "Start session");
    assert_eq!(row.detail.text, "New session in gamma project");
    assert!(view.rows.iter().all(|row| !row.dimmed));
    let request = fixture.request(PaletteCommand::Activate);
    assert_eq!(request.kind, PaletteRequestKind::Open(local("gamma")));
}

#[test]
fn an_exact_name_is_selected_first_even_among_new_sessions() {
    let mut fixture = Fixture::new();
    fixture.search("beta");

    assert_eq!(fixture.rows()[0], "Sessions: beta-1 -> Attach");
    assert_eq!(fixture.selected().as_deref(), Some("New beta"));
    let request = fixture.request(PaletteCommand::Activate);
    assert_eq!(request.kind, PaletteRequestKind::Open(local("beta")));
}

#[test]
fn a_new_session_here_is_selected_before_another_hosts_exact_offer() {
    let mut fixture = Fixture::new();
    fixture.catalog = TerminalCatalog::from_sources(
        ProfileId::try_new(1).unwrap(),
        vec![profile(1, "Work", &["KIT"])],
        &[project("KIT", "kite")],
        &[session_name("kite")],
        vec![RemoteHostSessions {
            connection: mimux_models::RemoteHostConnection::default(),
            host: host("notebook"),
            listing: RemoteHostListing::Running(Vec::new()),
            wake: mimux_models::RemoteHostWake::default(),
            wakeable_hosts: Vec::new(),
        }],
        &[],
    );
    fixture.tabs = vec![(tab(1), local("kite"), false)];
    fixture.shown = Some(local("kite"));
    assert_eq!(
        fixture.open(PalettePage::Sessions, SessionsScope::WithoutTab),
        None
    );
    fixture.search("kite");

    assert_eq!(
        fixture.rows(),
        [
            "Start new: New kite-1 -> Start session",
            "Start new: New kite (notebook) -> Start on notebook",
        ]
    );
    assert_eq!(fixture.selected().as_deref(), Some("New kite-1"));
    let request = fixture.request(PaletteCommand::Activate);
    assert_eq!(request.kind, PaletteRequestKind::Open(local("kite-1")));
}

#[test]
fn search_matches_projects_and_hosts_and_marks_matched_characters() {
    let mut fixture = Fixture::new();
    fixture.search("noteb");
    let view = fixture.view();
    assert!(view.rows.iter().all(|row| matches!(
        &row.host,
        Some(HostChip::Remote { host, .. }) if host.positions == [0, 1, 2, 3, 4]
    )));

    fixture.search("gamma proj");
    let view = fixture.view();
    let row = view.selected_row().unwrap();
    assert_eq!(row.title.text, "New gamma");
    assert_eq!(
        row.detail.text,
        "New session in gamma project, outside this profile"
    );
    let marked: String = row
        .detail
        .positions
        .iter()
        .map(|position| row.detail.text.chars().nth(*position).unwrap())
        .collect();
    assert_eq!(marked, "gamma proj");
}

#[test]
fn enter_switches_an_open_tab_here_and_asks_the_desktop_for_everything_else() {
    let mut fixture = Fixture::new();
    fixture.tabs = vec![(tab(7), local("alpha"), false)];

    assert_eq!(
        fixture.command(PaletteCommand::Activate),
        Some(PaletteEffect::SelectTab(tab(7)))
    );
    fixture.search("alpha");
    fixture.command(PaletteCommand::Down);
    assert_eq!(fixture.selected().as_deref(), Some("alpha"));
    let attach = fixture.request(PaletteCommand::Activate);
    assert_eq!(
        attach.kind,
        PaletteRequestKind::Open(remote("notebook", "alpha"))
    );
    assert!(fixture.view().pending);

    fixture.search("gamma-1");
    let blocked = fixture.command(PaletteCommand::Activate);
    assert_eq!(blocked, None);
    assert!(matches!(fixture.view().notice, Some(Notice::Hint(_))));

    fixture.palette.reply(PaletteReply {
        id: attach.id,
        outcome: PaletteOutcome::Done,
    });
    let available = fixture.request(PaletteCommand::Activate);
    assert_eq!(
        available.kind,
        PaletteRequestKind::OpenAvailable(local("gamma-1"))
    );
}

#[test]
fn killing_asks_inline_first_and_only_for_running_profile_sessions() {
    let mut fixture = Fixture::new();
    fixture.search("beta-1");
    assert_eq!(fixture.command(PaletteCommand::Kill), None);
    let kill = fixture.view().kill.unwrap();
    assert_eq!(kill.row, 0);
    assert_eq!(kill.title, "Kill beta-1 on this machine?");
    assert_eq!(fixture.view().footer[0].label, "kill session");

    assert_eq!(fixture.command(PaletteCommand::Dismiss), None);
    assert_eq!(fixture.view().kill, None);
    assert_eq!(fixture.view().text, "beta-1");

    fixture.command(PaletteCommand::Kill);
    let request = fixture.request(PaletteCommand::Activate);
    assert_eq!(request.kind, PaletteRequestKind::Kill(local("beta-1")));
    fixture.palette.reply(PaletteReply {
        id: PaletteRequestId(request.id.0 + 1),
        outcome: PaletteOutcome::Failed("stale".to_owned()),
    });
    assert!(fixture.view().pending);
    fixture.palette.reply(PaletteReply {
        id: request.id,
        outcome: PaletteOutcome::Done,
    });
    assert_eq!(
        fixture.view().notice,
        Some(Notice::Success("Killed beta-1.".to_owned()))
    );

    for (query, hint) in [
        ("beta-2", "beta-2 is not running."),
        (
            "gamma",
            "Add this project to the profile before managing its sessions.",
        ),
    ] {
        fixture.search(query);
        fixture.command(PaletteCommand::Kill);
        assert_eq!(fixture.view().kill, None);
        assert_eq!(fixture.view().notice, Some(Notice::Hint(hint.to_owned())));
    }
}

#[test]
fn closing_a_row_closes_only_its_tab() {
    let mut fixture = Fixture::new();
    fixture.tabs = vec![(tab(7), local("alpha"), false)];
    assert_eq!(
        fixture.command(PaletteCommand::CloseTab),
        Some(PaletteEffect::CloseTab(tab(7)))
    );
    fixture.search("beta-1");
    assert_eq!(fixture.command(PaletteCommand::CloseTab), None);
    assert_eq!(
        fixture.view().notice,
        Some(Notice::Hint("beta-1 has no open tab.".to_owned()))
    );
}

#[test]
fn escape_steps_back_and_hides_only_with_a_tab_to_return_to() {
    let mut fixture = Fixture::new();
    fixture.search("alp");
    assert_eq!(fixture.command(PaletteCommand::Dismiss), None);
    assert_eq!(fixture.view().text, "");
    fixture.command(PaletteCommand::NextPage);
    assert_eq!(fixture.view().page, PalettePage::Profiles);
    assert_eq!(fixture.command(PaletteCommand::Dismiss), None);
    assert_eq!(fixture.view().page, PalettePage::Sessions);
    assert_eq!(
        fixture.command(PaletteCommand::Dismiss),
        Some(PaletteEffect::Hide)
    );
    fixture.hideable = false;
    assert_eq!(fixture.command(PaletteCommand::Dismiss), None);
}

#[test]
fn an_opening_on_a_session_selects_it_once_the_catalog_lists_it() {
    let opening = || PaletteOpening {
        session: Some(local("beta-2")),
        ..PaletteOpening::default()
    };
    let mut fixture = Fixture::new();
    let listed = std::mem::replace(&mut fixture.catalog, Fixture::without_projects().catalog);
    fixture.open_on(opening());
    assert_eq!(fixture.selected().as_deref(), Some("New project…"));
    fixture.catalog = listed;
    assert_eq!(fixture.selected().as_deref(), Some("New beta-2"));

    fixture.search("new");
    fixture.with_context(|palette, context| palette.show_sessions(opening(), context));
    assert_eq!(fixture.view().text, "", "the search could hide the session");
    assert_eq!(fixture.selected().as_deref(), Some("New beta-2"));
}
