#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

//! Drives the desktop task and a headless window shell against a real server whose multiplexer
//! is a stub executable, answering the desktop as the GTK window does.

use std::path::Path;

use mimux_gui::{
    desktop::{DesktopOptions, DesktopTask},
    summon_context::{SummonContext, SummonTab},
    window_shell::{RequestedProfile, TabStop, WindowShell, row::TabLabel, tabs::NativeTabId},
};
use mimux_models::{agents::SessionMark, connections::ConfiguredServerPort};
use mimux_wire::{ghostty::SavedSettings, pb};
use support::{
    Server,
    desktop::{
        Fixture, keys, panes_listing, selected, session_tmux, shows, tab, type_into,
        unconfigured_ghostty,
    },
    local, project, remote_host, write_executable,
};

use crate::support;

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
        inherited: unconfigured_ghostty,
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
    assert_eq!(
        SummonContext::from_shell(shell, false).tab,
        Some(SummonTab {
            session: local("beta"),
            project: Some(project("BET")),
        }),
        "the Ask window hears of the shown tab and its project"
    );
    fixture
        .window
        .until("showed Work as connected", |shell| {
            shell.status().connected && shell.status().profile_name() == Some("Work")
        })
        .await;

    let alpha = tab(&fixture.window.shell, "alpha").unwrap();
    fixture.window.shell.close_by_user(alpha);
    assert_eq!(keys(&fixture.window.shell), ["1:beta"]);
    fixture.wait_for_saved_tabs(fixture.work, &["beta"]).await;
    assert!(
        !fixture.tmux_calls().contains("kill-session"),
        "{}",
        fixture.tmux_calls()
    );
    assert_eq!(keys(&fixture.window.shell), ["1:beta"]);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_kill_ends_the_session_and_its_tab_and_drops_its_saved_tab() {
    let mut fixture = Fixture::start().await;
    fixture.restored().await;

    fixture.window.shell.kill_session(local("beta"));

    fixture
        .window
        .until("killed beta and closed its tab", |shell| {
            tab(shell, "beta").is_none()
        })
        .await;
    assert!(
        fixture.tmux_calls().contains("kill-session -t =beta"),
        "{}",
        fixture.tmux_calls()
    );
    fixture.wait_for_saved_tabs(fixture.work, &["alpha"]).await;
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

    fixture
        .window
        .shell
        .select_profile(RequestedProfile::NameOrId("Phone".to_owned()));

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
    let settings = fixture.port_directory().join("desktop.json");
    let settings: SavedSettings =
        serde_json::from_slice(&std::fs::read(settings).unwrap()).unwrap();
    assert_eq!(settings.profile, Some(fixture.phone));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_desktop_restores_switches_and_replaces_tabs_around_the_settings_tab() {
    let mut fixture = Fixture::start_with(
        |executables| {
            write_executable(executables, "mimux", "#!/bin/sh\nexec sleep 600\n");
        },
        "",
    )
    .await;
    assert!(fixture.window.shell.open_settings());
    let settings = fixture.window.shell.tabs().settings().unwrap();

    // Restoring lands on the first saved tab, and the Settings tab stays after the restored ones.
    fixture.restored().await;
    let shell = &mut fixture.window.shell;
    assert_eq!(selected(shell), tab(shell, "beta"));
    assert_eq!(shell.tabs().row().last(), Some(&settings));
    shell.select(settings);
    shell.select_profile(RequestedProfile::NameOrId("Phone".to_owned()));
    fixture
        .window
        .until("switched to Phone's saved tabs", |shell| {
            keys(shell) == ["2:gamma", "1:beta"]
        })
        .await;
    assert_eq!(selected(&fixture.window.shell), Some(settings));

    for session in ["gamma", "beta"] {
        let id = tab(&fixture.window.shell, session).unwrap();
        fixture.window.shell.close_by_user(id);
    }
    fixture
        .window
        .until("put a picker in the last session tab's place", |shell| {
            keys(shell) == ["settings"]
        })
        .await;
    fixture.wait_for_saved_tabs(fixture.phone, &[]).await;
    let shell = &fixture.window.shell;
    assert_eq!(shell.tabs().settings(), Some(settings));
    assert_eq!(selected(shell), Some(settings));
    assert!(shell.terminal(settings).is_some());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_settings_launch_selects_settings_after_saved_sessions_restore() {
    let mut fixture = Fixture::start_with(
        |executables| {
            write_executable(executables, "mimux", "#!/bin/sh\nexec sleep 600\n");
        },
        "",
    )
    .await;
    fixture.window.shell.open_settings_when_connected();
    fixture.restored().await;
    let shell = &fixture.window.shell;
    assert_eq!(selected(shell), shell.tabs().settings());
    assert!(shell.tabs().settings().is_some());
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

/// Runs `alpha` on `notebook`, whose program `vim` titles itself `notes.md` in its pane scans and
/// whose activity observer follows `remote-output`, as [`remote_host`] describes. This machine's
/// pane scans find no panes, so its activity is known.
fn notebook_with_titled_alpha(executables: &Path) {
    panes_listing(executables, "exit 0");
    remote_host(executables, &["alpha"]);
    std::fs::write(
        executables.join("remote-panes"),
        "%7\talpha\t1\tvim\tnotes.md\n",
    )
    .unwrap();
    std::fs::write(executables.join("remote-output"), "").unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tab_on_another_host_shows_its_program_title_and_attention() {
    let mut fixture = Fixture::start_with(
        notebook_with_titled_alpha,
        "[remote]\nhosts = [\"notebook\"]\n",
    )
    .await;
    fixture.restored().await;
    let mut settings = fixture.client.system_settings();
    fixture
        .window
        .during(
            settings.set_terminal_tab_title_mode(pb::SetTerminalTabTitleModeRequest {
                terminal_tab_title_mode: pb::TerminalTabTitleMode::NameAndTerminal.into(),
            }),
        )
        .await
        .unwrap();
    let mut tabs = fixture.client.profile_terminal_tabs();
    fixture
        .window
        .during(
            tabs.open_profile_terminal_tab(pb::OpenProfileTerminalTabRequest {
                profile_id: fixture.work,
                session_name: "alpha".to_owned(),
                host: Some("notebook".to_owned()),
                insert_after: None,
            }),
        )
        .await
        .unwrap();
    let entry = |shell: &WindowShell, remote: bool| {
        shell
            .tab_row()
            .into_iter()
            .find(|entry| entry.host.is_some() == remote && entry.label.primary == "alpha")
    };
    let titled = TabLabel {
        primary: "alpha".to_owned(),
        program: Some("notes.md".to_owned()),
    };
    fixture
        .window
        .until("titled the notebook tab after its program", |shell| {
            entry(shell, true).is_some_and(|entry| entry.label == titled)
        })
        .await;
    let shell = &fixture.window.shell;
    assert_eq!(
        entry(shell, false).unwrap().label.program,
        None,
        "this machine's namesake keeps its own title"
    );
    let remote = entry(shell, true).unwrap();
    assert!(!remote.selected && remote.mark.is_none());

    let observing = fixture.executables.path().join("remote-observing");
    fixture
        .window
        .until("observed the notebook session", |_| observing.exists())
        .await;
    // A bell rung before the stub follows its output, or before the server holds the observer's
    // first attention, marks nothing, so it rings again until one marks the tab.
    let mut output = std::fs::OpenOptions::new()
        .append(true)
        .open(fixture.executables.path().join("remote-output"))
        .unwrap();
    fixture
        .window
        .until_nudged(
            "marked the notebook tab for attention",
            |shell| {
                entry(shell, true).is_some_and(|entry| entry.mark == Some(SessionMark::Attention))
            },
            || std::io::Write::write_all(&mut output, b"%output %7 ring\\007\n").unwrap(),
        )
        .await;
    assert_eq!(entry(&fixture.window.shell, false).unwrap().mark, None);
}
