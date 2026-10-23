#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

//! Drives the desktop task and a headless window shell against a real server whose multiplexer
//! is a stub executable, answering the desktop as the GTK window does.

use mimux_gui::{
    desktop::{DesktopOptions, DesktopTask},
    window_shell::{TabStop, WindowShell, tabs::NativeTabId},
};
use mimux_models::connections::ConfiguredServerPort;
use mimux_wire::ghostty::SavedSettings;
use support::{
    Server, WAIT_MAX,
    desktop::{Fixture, POLL_INTERVAL, keys, selected, session_tmux, shows, tab, type_into},
};

mod support;

#[tokio::test(flavor = "multi_thread")]
async fn a_server_without_an_active_profile_asks_for_one() {
    let executables = tempfile::tempdir().unwrap();
    session_tmux(executables.path());
    let server = Server::start(executables.path(), "");
    let configuration = tempfile::tempdir().unwrap();

    let error = DesktopTask::start(DesktopOptions {
        access: server.access(),
        port: ConfiguredServerPort::try_new(server.port()).unwrap(),
        profile: None,
        configuration: configuration.path().join("config.toml"),
    })
    .await
    .err()
    .unwrap();

    assert!(
        format!("{error:#}").contains("create a profile in Mimux first"),
        "{error:#}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn saved_tabs_replace_the_startup_picker_and_a_user_close_keeps_the_session() {
    let mut fixture = Fixture::start().await;
    assert_eq!(keys(&fixture.window.shell), [""]);

    fixture.restored().await;
    let shell = &fixture.window.shell;
    assert_eq!(selected(shell), tab(shell, "beta"));
    fixture
        .window
        .until("showed Work as connected", |shell| {
            shell.status().connected && shell.status().profile_name() == Some("Work")
        })
        .await;

    let alpha = tab(&fixture.window.shell, "alpha").unwrap();
    fixture.window.shell.close_by_user(alpha);
    assert_eq!(keys(&fixture.window.shell), ["1:beta"]);
    let closed = tokio::time::timeout(WAIT_MAX, async {
        while fixture.saved_tabs(fixture.work).await != ["beta"] {
            tokio::time::sleep(POLL_INTERVAL).await;
        }
    })
    .await;
    assert!(closed.is_ok(), "the server kept alpha's saved tab");
    assert!(
        !fixture.tmux_calls().contains("kill-session"),
        "{}",
        fixture.tmux_calls()
    );
    assert_eq!(keys(&fixture.window.shell), ["1:beta"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_profile_switch_keeps_shared_sessions_terminals_and_replaces_the_others() {
    let mut fixture = Fixture::start().await;
    fixture.restored().await;
    let beta = tab(&fixture.window.shell, "beta").unwrap();
    type_into(&fixture.window.shell, "beta", "before the switch\n");
    fixture
        .window
        .until("echoed into beta", |shell| {
            shows(shell, "beta", "ECHO before the switch")
        })
        .await;

    fixture.window.shell.select_profile("Phone".to_owned());

    fixture
        .window
        .until("switched to Phone's saved tabs", |shell| {
            keys(shell) == ["2:gamma", "1:beta"] && shows(shell, "gamma", "ATTACHED gamma")
        })
        .await;
    let shell = &fixture.window.shell;
    assert_eq!(tab(shell, "beta"), Some(beta));
    assert_eq!(selected(shell), Some(beta));
    assert!(shows(shell, "beta", "ECHO before the switch"));
    let beta_attachments = fixture
        .tmux_calls()
        .lines()
        .filter(|call| call.contains("set-option -w -t =beta:"))
        .count();
    assert_eq!(beta_attachments, 1, "{}", fixture.tmux_calls());
    fixture
        .window
        .until("showed Phone", |shell| {
            shell.status().profile_name() == Some("Phone")
        })
        .await;
    let settings = mimux_gui::port_directory::path(
        &fixture.configuration.path().join("config.toml"),
        ConfiguredServerPort::try_new(fixture.server.port()).unwrap(),
    )
    .join("desktop.json");
    let settings: SavedSettings =
        serde_json::from_slice(&std::fs::read(settings).unwrap()).unwrap();
    assert_eq!(settings.profile, Some(fixture.phone));
}

#[tokio::test(flavor = "multi_thread")]
async fn an_ended_session_stops_its_tab_until_reopening_replaces_it() {
    let mut fixture = Fixture::start().await;
    fixture.restored().await;
    let beta = tab(&fixture.window.shell, "beta").unwrap();

    type_into(&fixture.window.shell, "beta", "exit\n");

    fixture
        .window
        .until("stopped beta's tab", |shell| {
            shell.stop(beta) == Some(&TabStop::SessionEnded)
                && shell.status().message.contains("saved tab retained")
        })
        .await;
    assert_eq!(keys(&fixture.window.shell), ["1:beta", "1:alpha"]);
    assert_eq!(fixture.saved_tabs(fixture.work).await, ["beta", "alpha"]);

    fixture.window.shell.reopen(beta);

    fixture
        .window
        .until("replaced the stopped tab", |shell| {
            tab(shell, "beta").is_some_and(|reopened| reopened != beta)
                && shows(shell, "beta", "ATTACHED beta")
        })
        .await;
    let shell = &fixture.window.shell;
    let reopened = tab(shell, "beta").unwrap();
    assert_eq!(keys(shell), ["1:beta", "1:alpha"]);
    assert_eq!(shell.stop(reopened), None);
    assert_eq!(selected(shell), Some(reopened));
}

#[tokio::test(flavor = "multi_thread")]
async fn closing_the_window_keeps_saved_tabs_and_ends_the_desktop() {
    let mut fixture = Fixture::start().await;
    fixture.restored().await;

    fixture.window.shell.teardown();

    let ended = fixture.window.during(&mut fixture.desktop).await;
    assert!(matches!(ended, Ok(Ok(()))), "{ended:?}");
    fixture
        .window
        .until("retired every terminal", WindowShell::retired)
        .await;
    assert_eq!(fixture.saved_tabs(fixture.work).await, ["beta", "alpha"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lost_server_disconnects_the_desktop_until_it_reconnects_with_the_same_tabs() {
    let mut fixture = Fixture::start().await;
    fixture.restored().await;
    let tab_ids = |shell: &WindowShell| -> Vec<NativeTabId> {
        shell.tab_row().iter().map(|entry| entry.id).collect()
    };
    let restored = tab_ids(&fixture.window.shell);

    fixture.server.restart(fixture.executables.path());

    fixture
        .window
        .until("showed the desktop reconnecting", |shell| {
            !shell.status().connected && shell.status().message.starts_with("Reconnecting")
        })
        .await;
    fixture
        .window
        .until("reconnected", |shell| shell.status().connected)
        .await;
    assert_eq!(keys(&fixture.window.shell), ["1:beta", "1:alpha"]);
    assert_eq!(tab_ids(&fixture.window.shell), restored);
    assert_eq!(fixture.saved_tabs(fixture.work).await, ["beta", "alpha"]);
}
