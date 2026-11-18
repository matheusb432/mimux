//! A quake started without its server: the lost-server panel's local shell, the quake's sessions
//! returning beside it once the server answers, and a server that refuses the quake.

use std::time::Duration;

use mimux_gui::{
    quake::list::QuakeList,
    server_link::ServerReach,
    window_shell::{WindowShell, tabs::NativeTabId},
};
use mimux_models::connections::ConnectionCredential;
use mimux_wire::terminal::TerminalData;

use super::{activate_row, quake_keys};
use crate::support::{
    self, Server,
    desktop::{Fixture, selected, shows, tab},
};

/// Bounds the wait for the quake's first attempt, which follows its first retry delay.
const REFUSAL_WAIT_MAX: Duration = Duration::from_secs(30);

fn local_shell(shell: &WindowShell) -> Option<NativeTabId> {
    shell.tabs().local_shells().first().copied()
}

fn local_shell_shows(shell: &WindowShell, text: &str) -> bool {
    local_shell(shell)
        .and_then(|id| shell.terminal(id))
        .is_some_and(|terminal| support::screen(terminal).contains(text))
}

#[tokio::test(flavor = "multi_thread")]
async fn a_quake_started_without_its_server_runs_a_local_shell_that_stays_once_its_sessions_return()
{
    let mut fixture = Fixture::start_quake("").await;
    fixture.quake_attached().await;
    fixture.server.stop();
    let link = fixture
        .relaunch_quake_awaiting_server(Server::credential)
        .await;

    let shell = &mut fixture.window.shell;
    let panel = shell.lost_server("tower").unwrap();
    assert!(panel.local_shell, "the panel offers a local shell");
    assert!(shell.new_tab_opens_local_shell());
    assert_eq!(shell.tabs().local_shells(), [], "nothing opens on its own");
    assert!(shell.open_local_shell());
    assert_eq!(
        shell.lost_server("tower"),
        None,
        "the panel steps aside while the local shell shows"
    );
    let id = local_shell(shell).unwrap();
    shell
        .terminal(id)
        .unwrap()
        .send_input(TerminalData::try_new(b"echo local-$((6*7))\r".to_vec()).unwrap())
        .unwrap();
    fixture
        .window
        .until("ran a command in the local shell", |shell| {
            local_shell_shows(shell, "local-42")
        })
        .await;

    fixture.server.start_again(fixture.executables.path());
    link.retry_now();
    fixture
        .window
        .until(
            "restored the quake's session beside the local shell",
            |shell| quake_keys(shell) == ["quake"] && shows(shell, "quake", "ATTACHED quake"),
        )
        .await;
    fixture.window.follow_reach(&link);
    let shell = &fixture.window.shell;
    assert_eq!(shell.tabs().local_shells(), [id]);
    assert_eq!(
        shell.tabs().shown_in_row(),
        Some(id),
        "the local shell stays shown"
    );
    assert!(local_shell_shows(shell, "local-42"));
    assert!(!shell.new_tab_opens_local_shell());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_local_shell_closed_before_the_server_answers_leaves_the_quake_on_the_session_shown_last()
{
    let mut fixture = Fixture::start_quake("").await;
    fixture.quake_attached().await;
    let mut list = QuakeList::default();
    activate_row(&mut fixture.window.shell, &mut list, "New session");
    fixture
        .window
        .until("showed a second scratch session", |shell| {
            selected(shell) == tab(shell, "quake-1") && shows(shell, "quake-1", "ATTACHED quake-1")
        })
        .await;
    fixture.server.stop();
    let link = fixture
        .relaunch_quake_awaiting_server(Server::credential)
        .await;

    let shell = &mut fixture.window.shell;
    assert!(shell.open_local_shell());
    shell.close_by_user(local_shell(shell).unwrap());
    assert_eq!(shell.tabs().local_shells(), []);

    fixture.server.start_again(fixture.executables.path());
    link.retry_now();
    fixture
        .window
        .until(
            "restored the quake on the session it showed last",
            |shell| {
                quake_keys(shell) == ["quake", "quake-1"]
                    && selected(shell) == tab(shell, "quake-1")
            },
        )
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_quake_whose_server_rejects_its_credential_says_so_and_waits_for_retry_now() {
    let mut fixture = Fixture::start_quake("").await;
    fixture.quake_attached().await;
    let link = fixture
        .relaunch_quake_awaiting_server(|| Ok(ConnectionCredential::from_bytes([0x17; 32])))
        .await;

    let mut reach = link.reach();
    let refused = tokio::time::timeout(
        REFUSAL_WAIT_MAX,
        reach.wait_for(|reach| matches!(reach, ServerReach::Refused { .. })),
    )
    .await;
    assert!(refused.is_ok(), "the quake never reported the refusal");
    fixture.window.follow_reach(&link);
    let shell = &fixture.window.shell;
    let panel = shell.lost_server("tower").unwrap();
    assert_eq!(panel.title, "The Mimux server refused this window");
    assert_eq!(panel.retry_at, None, "it waits for Retry now");
    assert!(
        panel
            .explanation
            .contains("It answered but refused: the host credential was rejected;"),
        "{}",
        panel.explanation
    );
    assert!(panel.local_shell, "the panel still offers a local shell");
    assert!(shell.new_tab_opens_local_shell());
}
