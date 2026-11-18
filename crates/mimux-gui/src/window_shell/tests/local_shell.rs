//! Local shell tabs: where they sit, what opens them, the lost-server panel stepping aside, their
//! bound, their ends, and what they refuse.

use super::*;
use crate::{
    quake::list::{QuakeContext, QuakeList},
    server_link::ServerReach,
    window_shell::{
        local_shell::LocalShellProgram, lost_server::SERVER_UNREACHABLE, tabs::LOCAL_SHELLS_MAX,
        uploads::DropCardView,
    },
};

/// A quake window whose local shell is `shell` in `directory`, an executable script that
/// records its working directory and `SHELL` in `started`, then runs `script`.
fn quake_window(script: &str) -> Window {
    let directory = tempfile::tempdir().unwrap();
    let shell = directory.path().join("shell");
    fs::write(
        &shell,
        format!(
            "#!/bin/sh\n\
             directory=\"$(dirname \"$0\")\"\n\
             printf '%s\\n' \"$PWD\" \"$SHELL\" >\"$directory/started.partial\"\n\
             mv \"$directory/started.partial\" \"$directory/started\"\n\
             {script}\n"
        ),
    )
    .unwrap();
    fs::set_permissions(&shell, fs::Permissions::from_mode(0o755)).unwrap();
    let program = LocalShellProgram::new(shell, directory.path().to_owned(), std::iter::empty());
    let HeadlessWindow {
        shell,
        events,
        notices,
        runtime,
    } = HeadlessWindow::with_programs(WindowCapabilities::QUAKE, None, Some(program));
    Window {
        shell,
        events,
        notices,
        directory,
        runtime,
    }
}

fn lost() -> ServerReach {
    ServerReach::Lost {
        cause: "connection refused".to_owned(),
        retry_at: Instant::now(),
    }
}

#[test]
fn a_local_shell_runs_at_home_after_the_session_tabs_and_out_of_the_desktops_sight() {
    let mut window = quake_window(PICKER_STAYS);
    window.update(&[], &["alpha"], &["alpha"]);
    assert!(window.shell.open_local_shell());
    assert_eq!(window.row(), ["alpha", "*Local shell"]);
    let shell = window.directory.path().join("shell");
    assert_eq!(
        window.recorded("started"),
        [
            window.directory.path().to_str().unwrap(),
            shell.to_str().unwrap()
        ]
    );
    assert_eq!(window.desktop_keys(), ["1:alpha"]);

    window.update(&[], &["beta"], &["beta", "alpha"]);
    assert_eq!(window.row(), ["beta", "alpha", "*Local shell"]);
    assert_eq!(window.closes_reported(), 0);
    assert!(window.shell.shows_local_shell());
    assert!(window.render(RenderRequest::ShowsLocalShell));
}

#[test]
fn the_new_tab_key_opens_a_local_shell_only_while_a_window_offering_one_lost_its_server() {
    let mut window = quake_window(PICKER_STAYS);
    assert!(!window.shell.new_tab_opens_local_shell());
    window.shell.set_server_reach(lost());
    assert!(window.shell.new_tab_opens_local_shell());
    window.shell.set_server_reach(ServerReach::Refused {
        reason: "the host credential was rejected".to_owned(),
        cause: "connecting: the host credential was rejected".to_owned(),
    });
    assert!(window.shell.new_tab_opens_local_shell());
    window.shell.set_server_reach(ServerReach::Reached);
    assert!(!window.shell.new_tab_opens_local_shell());

    let mut main = super::window(None, WindowCapabilities::MAIN);
    main.shell.set_server_reach(lost());
    assert!(!main.shell.new_tab_opens_local_shell());
    assert!(!main.shell.open_local_shell());
    assert_eq!(
        main.shell.lost_server("tower").map(|view| view.local_shell),
        Some(false)
    );
}

#[test]
fn the_lost_server_panel_offers_a_local_shell_and_steps_aside_while_one_shows() {
    let mut window = quake_window(PICKER_STAYS);
    window.update(&[], &["alpha"], &["alpha"]);
    window.shell.set_server_reach(lost());
    assert_eq!(
        window
            .shell
            .lost_server("tower")
            .map(|view| view.local_shell),
        Some(true)
    );
    assert!(window.shell.open_local_shell());
    assert_eq!(window.shell.lost_server("tower"), None);
    assert!(
        window.shell.server_lost(),
        "the header and the quake's list follow the server, not the panel"
    );
    assert_eq!(window.shell.server_notice(), Some(SERVER_UNREACHABLE));
    window.shell.select(window.session("alpha"));
    assert!(window.shell.lost_server("tower").is_some());
}

#[test]
fn the_lost_server_panel_takes_the_startup_pickers_place_and_a_local_shell_unpins_the_list() {
    let mut window = quake_window(PICKER_STAYS);
    let list = QuakeList::default();
    assert!(window.shell.palette_shown());
    window.shell.set_server_reach(lost());
    assert!(!window.shell.palette_shown());
    assert_eq!(window.shell.palette_view(), None);
    assert!(window.shell.lost_server("tower").is_some());
    assert!(
        list.view(&QuakeContext::from_shell(&window.shell))
            .is_some_and(|view| view.pinned),
        "an empty quake keeps its list"
    );

    assert!(window.shell.open_local_shell());
    assert_eq!(
        list.view(&QuakeContext::from_shell(&window.shell)),
        None,
        "a local shell is a tab the list can give way to"
    );
    window.shell.set_server_reach(ServerReach::Reached);
    assert!(!window.shell.palette_shown());
}

#[test]
fn opening_past_the_bound_shows_the_last_local_shell() {
    let mut window = quake_window(PICKER_STAYS);
    for _ in 0..=LOCAL_SHELLS_MAX {
        assert!(window.shell.open_local_shell());
    }
    let local_shells = window.shell.tabs().local_shells().to_vec();
    assert_eq!(local_shells.len(), LOCAL_SHELLS_MAX);
    assert_eq!(
        window.shell.tabs().shown_in_row(),
        local_shells.last().copied()
    );
}

#[test]
fn an_exiting_shell_closes_its_tab_whatever_its_status() {
    for script in ["exit 0", "exit 3"] {
        let mut window = quake_window(script);
        window.update(&[], &["alpha"], &["alpha"]);
        assert!(window.shell.open_local_shell());
        window.until_finished();
        assert_eq!(window.row(), ["*alpha"], "{script}");
        assert_eq!(window.closes_reported(), 0);
    }
}

#[test]
fn files_dropped_on_a_local_shell_are_refused_with_the_reason() {
    let mut window = quake_window(PICKER_STAYS);
    assert!(window.shell.open_local_shell());
    assert!(!window.shell.begin_drag());
    assert_eq!(
        window.shell.drop_card(),
        Some(DropCardView::Refused {
            title: "Can’t upload to a local shell".to_owned(),
            reason: "It runs on this computer, outside the Mimux server, which uploads go \
                     through. Drop the files on a server session’s tab."
                .to_owned(),
        })
    );
}
