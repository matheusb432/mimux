#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

//! Drives tab terminals against a real server whose multiplexer and SSH are stub executables.

use std::{
    path::Path,
    time::{Duration, Instant},
};

use mimux_gui::tab_terminal::{
    AttachError, AttachmentState, HiddenRemoteStream, SendInputError, TabTerminal, TabTerminalEnd,
    TabTerminalEvent, UserInput, UserInputSender,
};
use mimux_models::{HostSession, RemoteHost, RemoteHostSessions, SessionName};
use mimux_terminal_engine::RenderFrame;
use mimux_transport::pause::TAB_HIDDEN_GRACE_MS;
use mimux_wire::terminal::{
    TERMINAL_DATA_BYTES_MAX, TerminalData, TerminalRejection, TerminalVisibility,
};
use support::{
    ATTACHED_PROGRAM, BACKGROUND_DEFAULT, Server, layout, lines, remote_host, screen, start_tab,
    start_tab_through, wait_for_attachment, wait_for_file, wait_for_screen, wait_until_file,
    wait_until_screen, within, write_executable,
};
use tokio::sync::watch;

use crate::support;

/// Reports `STALLED`, then holds its terminal without reading its input, as a hung program does.
const STALLED_PROGRAM: &str = "stty raw -echo\nprintf 'STALLED\\n'\nexec sleep 600\n";

/// Records every invocation beside itself; `itest` exists and attaches to `attached_program`.
fn local_tmux(directory: &Path, attached_program: &str) {
    write_executable(
        directory,
        "tmux",
        &format!(
            r#"#!/bin/bash
printf '%s\n' "$*" >> "$(dirname "$0")/calls"
case "$*" in
  'list-sessions -F #{{session_name}}:#{{session_attached}}') printf 'itest:0\n' ;;
  'has-session -t =itest') exit 0 ;;
  'has-session -t ='*) exit 1 ;;
  'refresh-client '*) exit 0 ;;
  '-N -u -T sync set-option -w -t =itest: window-size smallest ; attach-session '*)
    ATTACHED=ATTACHED
    {attached_program} ;;
  *) exit 64 ;;
esac
"#
        ),
    );
}

/// Runs `alpha` on `notebook`, as [`support::remote_host`] describes; this machine's tmux answers
/// every command without doing anything.
fn remote_ssh(directory: &Path) {
    write_executable(directory, "tmux", "#!/bin/sh\nexit 0\n");
    remote_host(directory, &["alpha"]);
}

fn notebook_alpha() -> HostSession {
    HostSession::remote(
        RemoteHost::try_new("notebook".to_owned()).unwrap(),
        session("alpha"),
    )
}

fn remote_server() -> (tempfile::TempDir, Server) {
    let executables = tempfile::tempdir().unwrap();
    remote_ssh(executables.path());
    let server = Server::start(executables.path(), "[remote]\nhosts = [\"notebook\"]\n");
    (executables, server)
}

fn session(name: &str) -> SessionName {
    SessionName::try_new(name.to_owned()).unwrap()
}

fn input(text: &str) -> TerminalData {
    TerminalData::try_new(text.as_bytes().to_vec()).unwrap()
}

fn local_server() -> (tempfile::TempDir, Server) {
    local_server_attaching(ATTACHED_PROGRAM)
}

fn local_server_attaching(attached_program: &str) -> (tempfile::TempDir, Server) {
    let executables = tempfile::tempdir().unwrap();
    local_tmux(executables.path(), attached_program);
    let server = Server::start(executables.path(), "");
    (executables, server)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_local_tab_renders_output_and_sends_input_size_replies_and_visibility() {
    let (executables, server) = local_server();
    let calls = executables.path().join("calls");
    let (tab, mut events) = start_tab(
        &server,
        HostSession::local(session("itest")),
        TerminalVisibility::Shown,
    )
    .await;

    wait_for_screen(&tab, "ATTACHED 24 80").await;
    assert!(matches!(
        *tab.attachment().borrow(),
        AttachmentState::Attached
    ));
    assert_eq!(
        tab.frame().with_frame(RenderFrame::background),
        BACKGROUND_DEFAULT,
        "the engine starts with the configured colors"
    );

    tab.send_input(input("hello\n")).unwrap();
    wait_for_screen(&tab, "ECHO hello").await;

    tab.send_input(input("query\n")).unwrap();
    wait_for_screen(&tab, "ANSWER [?62;").await;

    tab.send_input(input("title\n")).unwrap();
    let mut program = tab.program();
    within(
        "the program's title",
        program.wait_for(|program| program.title == "fixture title"),
    )
    .await
    .unwrap();
    tab.send_input(input("bell\n")).unwrap();
    assert_eq!(
        within("the bell", events.next()).await,
        Some(TabTerminalEvent::Bell)
    );

    tab.set_layout(layout(100, 30));
    let resized = tokio::time::timeout(support::WAIT_MAX, async {
        while !screen(&tab).contains("SIZE 30 100") {
            tab.send_input(input("size\n")).unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    })
    .await;
    assert!(resized.is_ok(), "{}", screen(&tab));
    assert_eq!(tab.frame().with_frame(RenderFrame::columns), 100);

    tab.set_visibility(TerminalVisibility::Hidden);
    wait_for_file(&calls, "-f ignore-size\n").await;
    tab.set_visibility(TerminalVisibility::Shown);
    wait_for_file(&calls, "-f !ignore-size\n").await;

    tab.close();
    assert!(matches!(
        within("the tab's end", tab.finished()).await,
        TabTerminalEnd::Closed
    ));
}

/// Enables visibility reports (mode 2033), then numbers each report it reads and prints its state.
const VISIBILITY_PROGRAM: &str = r#"
    stty -echo -icanon min 1
    printf '\033[?2033h'
    count=0
    while IFS= read -r -d n report; do
      count=$((count + 1))
      printf 'REPORT%s=%s\n' "$count" "${report##*;}"
    done
"#;

#[tokio::test(flavor = "multi_thread")]
async fn a_program_that_enables_visibility_reports_learns_when_its_tab_hides_and_shows() {
    let (_executables, server) = local_server_attaching(VISIBILITY_PROGRAM);
    let (tab, _events) = start_tab(
        &server,
        HostSession::local(session("itest")),
        TerminalVisibility::Shown,
    )
    .await;

    wait_for_screen(&tab, "REPORT1=1").await;
    tab.set_visibility(TerminalVisibility::Hidden);
    wait_for_screen(&tab, "REPORT2=2").await;
    tab.set_visibility(TerminalVisibility::Shown);
    wait_for_screen(&tab, "REPORT3=1").await;

    tab.close();
    assert!(matches!(
        within("the tab's end", tab.finished()).await,
        TabTerminalEnd::Closed
    ));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hidden_tab_attaches_without_sizing_the_shared_window() {
    let (executables, server) = local_server();
    let (tab, _events) = start_tab(
        &server,
        HostSession::local(session("itest")),
        TerminalVisibility::Hidden,
    )
    .await;

    wait_for_screen(&tab, "ATTACHED 24 80").await;
    let calls = std::fs::read_to_string(executables.path().join("calls")).unwrap();
    assert!(
        calls.contains("attach-session -f ignore-size -t =itest"),
        "{calls}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_exiting_session_ends_its_tab_after_its_output() {
    let (_executables, server) = local_server();
    let (tab, _events) = start_tab(
        &server,
        HostSession::local(session("itest")),
        TerminalVisibility::Shown,
    )
    .await;
    wait_for_screen(&tab, "ATTACHED").await;

    tab.send_input(input("last words\n")).unwrap();
    tab.send_input(input("exit\n")).unwrap();

    assert!(matches!(
        within("the tab's end", tab.finished()).await,
        TabTerminalEnd::SessionEnded
    ));
    assert!(screen(&tab).contains("ECHO last words"), "{}", screen(&tab));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_missing_session_ends_its_tab_with_the_rejection() {
    let (_executables, server) = local_server();
    let (tab, _events) = start_tab(
        &server,
        HostSession::local(session("missing")),
        TerminalVisibility::Shown,
    )
    .await;

    let end = within("the tab's end", tab.finished()).await;
    assert!(
        matches!(
            &end,
            TabTerminalEnd::Rejected(TerminalRejection::SessionNotFound { session_name })
                if session_name.as_ref() == "missing"
        ),
        "{end:?}"
    );
}

/// Sends `chunk` until the tab has refused it for a while, and returns why. A refusal that lasts
/// marks queues full up to a stalled stream; a brief one only shows the terminal thread catching
/// up.
async fn send_until_stalled(input: &UserInputSender, chunk: &TerminalData) -> SendInputError {
    const STALL_SETTLE: Duration = Duration::from_millis(500);
    const REFUSED_RETRY_INTERVAL: Duration = Duration::from_millis(5);
    let mut accepted_at = Instant::now();
    loop {
        match input.send(UserInput::Bytes(chunk.clone())) {
            Ok(()) => accepted_at = Instant::now(),
            Err(SendInputError::Full) if accepted_at.elapsed() < STALL_SETTLE => {
                tokio::time::sleep(REFUSED_RETRY_INTERVAL).await;
            }
            Err(error) => return error,
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn closing_ends_a_tab_whose_stream_stopped_taking_input() {
    // Well under the stream's send timeout, which a close waiting on a stalled send would take.
    const CLOSE_MAX: Duration = Duration::from_secs(5);
    let (_executables, server) = local_server_attaching(STALLED_PROGRAM);
    let (tab, _events) = start_tab(
        &server,
        HostSession::local(session("itest")),
        TerminalVisibility::Shown,
    )
    .await;
    wait_for_screen(&tab, "STALLED").await;

    // Input fills the program's terminal, the server's queue, and the stream's flow control
    // window, then the queues in front of the stream until the tab refuses more.
    let chunk = TerminalData::try_new(vec![b'x'; TERMINAL_DATA_BYTES_MAX]).unwrap();
    let user_input = tab.input();
    let refused = within("the tab's refusal", send_until_stalled(&user_input, &chunk)).await;
    assert!(matches!(refused, SendInputError::Full), "{refused:?}");

    tab.close();
    let ended = tokio::time::timeout(CLOSE_MAX, tab.finished()).await;
    assert!(matches!(ended, Ok(TabTerminalEnd::Closed)), "{ended:?}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_restart_keeps_the_tab_and_reattaches_it() {
    let (executables, mut server) = local_server();
    let (tab, _events) = start_tab(
        &server,
        HostSession::local(session("itest")),
        TerminalVisibility::Shown,
    )
    .await;
    wait_for_screen(&tab, "ATTACHED").await;
    tab.send_input(input("before restart\n")).unwrap();
    wait_for_screen(&tab, "ECHO before restart").await;

    server.restart(executables.path());

    // A fresh multiplexer attachment starts from a blank screen.
    wait_until_screen(&tab, "showed a fresh attachment", |screen| {
        screen.contains("ATTACHED") && !screen.contains("before restart")
    })
    .await;
    wait_for_attachment(&tab, |state| matches!(state, AttachmentState::Attached)).await;
    tab.send_input(input("after restart\n")).unwrap();
    wait_for_screen(&tab, "ECHO after restart").await;
    assert!(!screen(&tab).contains("before restart"), "{}", screen(&tab));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_remote_tab_survives_lost_connections_and_ends_when_detached() {
    let (executables, server) = remote_server();
    let (tab, _events) = start_tab(&server, notebook_alpha(), TerminalVisibility::Shown).await;
    wait_for_screen(&tab, "REMOTE_ATTACHED 24 80").await;
    tab.send_input(input("first\n")).unwrap();
    wait_for_screen(&tab, "ECHO first").await;

    let offline = executables.path().join("remote-offline");
    std::fs::write(&offline, "").unwrap();
    tab.send_input(input("drop\n")).unwrap();
    // The relay the host does not answer names it, and the tab waits for it instead of ending.
    let refused_as_unavailable = |state: &AttachmentState| {
        matches!(
            state,
            AttachmentState::Disconnected { cause, .. }
                if matches!(
                    cause.as_ref(),
                    AttachError::HostUnavailable(unavailable)
                        if unavailable.host().as_ref() == "notebook"
                )
        )
    };
    wait_for_attachment(&tab, refused_as_unavailable).await;
    let attempts = executables.path().join("remote-failed-connections");
    wait_for_file(&attempts, "failed").await;
    // Retries while the server lists the host as unreachable are refused without another relay.
    let first_retry_at = retry_time(&tab.attachment().borrow());
    assert!(
        first_retry_at.is_some(),
        "the refused tab left its wait before its retry"
    );
    let retried = |state: &AttachmentState| {
        refused_as_unavailable(state) && retry_time(state) != first_retry_at
    };
    let mut attachment = tab.attachment();
    within("a retried refusal", async {
        while !retried(&attachment.borrow_and_update()) {
            tab.retry_now();
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await;
    assert_eq!(std::fs::read_to_string(&attempts).unwrap(), "failed\n");
    assert!(screen(&tab).contains("ECHO first"), "{}", screen(&tab));
    assert!(
        !screen(&tab).contains("ssh: host unreachable"),
        "{}",
        screen(&tab)
    );
    std::fs::remove_file(&offline).unwrap();
    wait_for_attachment(&tab, |state| matches!(state, AttachmentState::Attached)).await;
    wait_for_screen(&tab, "REMOTE_ATTACHED 24 80").await;
    tab.send_input(input("second\n")).unwrap();
    wait_for_screen(&tab, "ECHO second").await;

    tab.send_input(input("detach\n")).unwrap();
    assert!(matches!(
        within("the tab's end", tab.finished()).await,
        TabTerminalEnd::SessionEnded
    ));
}

/// Keeps `reports` holding the hosts `server` lists, as the window's server link does.
async fn report_remote_hosts(server: &Server, reports: watch::Sender<Vec<RemoteHostSessions>>) {
    let client = server.client().await;
    loop {
        let listed = client
            .terminal_sessions()
            .list_terminal_sessions(mimux_client::request(
                mimux_wire::pb::ListTerminalSessionsRequest {},
            ))
            .await;
        if let Ok(listed) = listed {
            let hosts = listed
                .into_inner()
                .remote_hosts
                .into_iter()
                .map(RemoteHostSessions::try_from)
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            reports
                .send_if_modified(|reported| std::mem::replace(reported, hosts.clone()) != hosts);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_remote_tab_waiting_on_its_host_attaches_as_soon_as_the_server_lists_it_answering() {
    let (executables, server) = remote_server();
    let (reports, remote_hosts) = watch::channel(Vec::new());
    let mut listed = remote_hosts.clone();
    let connector = server.connector().await.with_remote_hosts(remote_hosts);
    let (tab, _events) = start_tab_through(connector, notebook_alpha(), TerminalVisibility::Shown);
    wait_for_screen(&tab, "REMOTE_ATTACHED 24 80").await;
    let reporter = report_remote_hosts(&server, reports);
    tokio::pin!(reporter);

    let offline = executables.path().join("remote-offline");
    std::fs::write(&offline, "").unwrap();
    tab.send_input(input(
        "drop
",
    ))
    .unwrap();
    let refused = |state: &AttachmentState| {
        matches!(
            state,
            AttachmentState::Disconnected { cause, .. }
                if matches!(cause.as_ref(), AttachError::HostUnavailable(_))
        )
    };
    let mut attachment = tab.attachment();
    // Each retry the server refuses doubles the tab's wait, until it waits close to its longest.
    let waits_long = |state: &AttachmentState| {
        refused(state)
            && retry_time(state).is_some_and(|retry_at| {
                retry_at.saturating_duration_since(Instant::now()) > Duration::from_secs(8)
            })
    };
    tokio::select! {
        () = &mut reporter => unreachable!("the reporter runs until the test ends"),
        () = within("a long wait on the host", async {
            while !waits_long(&attachment.borrow_and_update()) {
                if refused(&attachment.borrow()) {
                    tab.retry_now();
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        }) => {}
    }
    let retry_at = retry_time(&tab.attachment().borrow()).unwrap();

    std::fs::remove_file(&offline).unwrap();
    let answering = |hosts: &Vec<RemoteHostSessions>| {
        hosts
            .iter()
            .any(|host| matches!(host.listing, mimux_models::RemoteHostListing::Running(_)))
    };
    tokio::select! {
        () = &mut reporter => unreachable!("the reporter runs until the test ends"),
        listed = within("the server listing notebook again", listed.wait_for(answering)) => {
            listed.unwrap();
        }
    }
    let answered = Instant::now();
    tokio::select! {
        () = &mut reporter => unreachable!("the reporter runs until the test ends"),
        () = wait_for_attachment(&tab, |state| matches!(state, AttachmentState::Attached)) => {}
    }
    let attached_after = answered.elapsed();
    assert!(
        Instant::now() + Duration::from_secs(3) < retry_at,
        "the tab attached {attached_after:?} after its host answered, as its own wait would"
    );
    assert!(
        attached_after < Duration::from_secs(2),
        "the tab attached {attached_after:?} after its host answered"
    );
    wait_for_screen(&tab, "REMOTE_ATTACHED 24 80").await;
}

/// When a disconnected tab reattaches next.
fn retry_time(state: &AttachmentState) -> Option<Instant> {
    match state {
        AttachmentState::Disconnected { retry_at, .. } => Some(*retry_at),
        _ => None,
    }
}

/// Starts this machine's server with `notebook` configured, whose `ssh` runs the installed CLI
/// against `host`, a second server that runs `itest` as [`local_server`] does.
fn server_relaying_to(host: &Server) -> (tempfile::TempDir, Server) {
    let executables = tempfile::tempdir().unwrap();
    write_executable(executables.path(), "tmux", "#!/bin/sh\nexit 0\n");
    let script = r#"#!/bin/bash
for argument in "$@"; do remote="$argument"; done
case "$remote" in
  "'mimux' 'terminal' 'list' '--json'") printf '["itest"]' ;;
  *"'mimux' 'terminal' 'panes' '--json'") printf '[]' ;;
  "'mimux' 'terminal' 'relay'") MIMUX_RUNTIME_DIR="@RUNTIME@" exec "@CLI@" --port @PORT@ terminal relay ;;
  *) exit 64 ;;
esac
"#;
    write_executable(
        executables.path(),
        "ssh",
        &script
            .replace("@CLI@", env!("CARGO_BIN_EXE_mimux-gui-test-cli"))
            .replace("@PORT@", &host.port().to_string())
            .replace("@RUNTIME@", &host.runtime_directory().to_string_lossy()),
    );
    let server = Server::start(executables.path(), "[remote]\nhosts = [\"notebook\"]\n");
    (executables, server)
}

#[tokio::test(flavor = "multi_thread")]
async fn a_remote_tab_shows_the_hosts_session_through_its_own_mimux() {
    let (host_executables, host) = local_server();
    let calls = host_executables.path().join("calls");
    let (_executables, server) = server_relaying_to(&host);
    let notebook_itest = HostSession::remote(
        RemoteHost::try_new("notebook".to_owned()).unwrap(),
        session("itest"),
    );
    let (tab, _events) = start_tab(&server, notebook_itest, TerminalVisibility::Shown).await;

    wait_for_screen(&tab, "ATTACHED 24 80").await;
    tab.send_input(input("hello\n")).unwrap();
    wait_for_screen(&tab, "ECHO hello").await;
    tab.send_input(input("query\n")).unwrap();
    wait_for_screen(&tab, "ANSWER [?62;").await;

    tab.set_layout(layout(100, 30));
    let resized = tokio::time::timeout(support::WAIT_MAX, async {
        while !screen(&tab).contains("SIZE 30 100") {
            tab.send_input(input("size\n")).unwrap();
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await;
    assert!(resized.is_ok(), "{}", screen(&tab));

    tab.set_visibility(TerminalVisibility::Hidden);
    wait_for_file(&calls, "-f ignore-size\n").await;
    tab.set_visibility(TerminalVisibility::Shown);
    wait_for_file(&calls, "-f !ignore-size\n").await;

    tab.send_input(input("exit\n")).unwrap();
    assert!(matches!(
        within("the tab's end", tab.finished()).await,
        TabTerminalEnd::SessionEnded
    ));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_tab_follows_its_surface_while_input_typed_during_its_handshake_piles_up() {
    let (executables, server) = remote_server();
    let hold = executables.path().join("remote-hold");
    std::fs::write(&hold, "").unwrap();
    let (tab, _events) = start_tab(&server, notebook_alpha(), TerminalVisibility::Shown).await;
    wait_for_file(
        &executables.path().join("remote-attachments"),
        "alpha shown",
    )
    .await;

    // Far more input than the stream queues, all of it typed before the handshake.
    let chunk = TerminalData::try_new(vec![b'x'; TERMINAL_DATA_BYTES_MAX]).unwrap();
    let user_input = tab.input();
    for _ in 0..100 {
        user_input.send(UserInput::Bytes(chunk.clone())).unwrap();
    }
    tab.set_layout(layout(100, 30));
    let mut updates = tab.frame_updates();
    // Shorter than the server waits for the host's `ssh`, after which the attempt fails.
    let resized = tokio::time::timeout(Duration::from_secs(8), async {
        while tab.frame().with_frame(RenderFrame::columns) != 100 {
            updates.changed().await.unwrap();
        }
    })
    .await;
    assert!(
        resized.is_ok(),
        "the terminal stopped following its surface during the handshake"
    );

    std::fs::remove_file(&hold).unwrap();
    wait_for_screen(&tab, "REMOTE_ATTACHED").await;
    let sized = tokio::time::timeout(support::WAIT_MAX, async {
        while !screen(&tab).contains("SIZE 30 100") {
            tab.send_input(input("size\n")).unwrap();
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await;
    assert!(sized.is_ok(), "{}", screen(&tab));
    assert!(!screen(&tab).contains("xxxx"), "{}", screen(&tab));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_hidden_remote_tab_tells_the_hosts_mimux_its_visibility() {
    let (executables, server) = remote_server();
    let flags = executables.path().join("remote-flags");
    let (tab, _events) = start_tab(&server, notebook_alpha(), TerminalVisibility::Shown).await;
    wait_for_screen(&tab, "REMOTE_ATTACHED 24 80").await;

    tab.set_visibility(TerminalVisibility::Hidden);
    wait_for_file(&flags, "hidden\n").await;
    tab.set_visibility(TerminalVisibility::Shown);
    wait_for_file(&flags, "hidden\nshown\n").await;
    tab.send_input(input("still here\n")).unwrap();
    wait_for_screen(&tab, "ECHO still here").await;

    let (hidden, _events) = start_tab(&server, notebook_alpha(), TerminalVisibility::Hidden).await;
    wait_for_screen(&hidden, "REMOTE_ATTACHED 24 80").await;
    let attachments = lines(&executables.path().join("remote-attachments"));
    assert!(
        attachments
            .get(1)
            .is_some_and(|attach| attach == "alpha hidden"),
        "a tab that starts hidden asks the host to attach hidden: {attachments:?}"
    );
}

/// Advances the paused test clock by `duration` a second at a time. After each second, a line
/// typed into `paced` echoes back before the clock moves on, so the server has answered real
/// round trips, as the stream connections' keep-alives need before their idle timeouts, however
/// slowly the machine runs.
async fn advance_paced_by(paced: &TabTerminal, duration: Duration) {
    for second in 1..=duration.as_secs() {
        tokio::time::pause();
        tokio::time::advance(Duration::from_secs(1)).await;
        tokio::time::resume();
        let tick = format!("tick-{second}.");
        paced.send_input(input(&format!("{tick}\n"))).unwrap();
        wait_for_screen(paced, &format!("ECHO {tick}")).await;
    }
}

#[tokio::test(flavor = "current_thread")]
async fn a_hidden_remote_tab_stays_attached_past_the_grace_period_where_its_window_keeps_it() {
    let (executables, server) = remote_server();
    let start = |hidden_remote| {
        let server = &server;
        async move {
            start_tab_through(
                server
                    .connector()
                    .await
                    .with_hidden_remote_stream(hidden_remote),
                notebook_alpha(),
                TerminalVisibility::Shown,
            )
        }
    };
    let (kept, _kept_events) = start(HiddenRemoteStream::StaysAttached).await;
    let (released, _released_events) = start(HiddenRemoteStream::DetachesAfterGrace).await;
    for tab in [&kept, &released] {
        wait_for_screen(tab, "REMOTE_ATTACHED 24 80").await;
        tab.set_visibility(TerminalVisibility::Hidden);
    }
    wait_until_file(
        &executables.path().join("remote-flags"),
        "told the host both tabs hid",
        |flags| flags.matches("hidden\n").count() == 2,
    )
    .await;

    advance_paced_by(
        &kept,
        Duration::from_millis(TAB_HIDDEN_GRACE_MS) + Duration::from_secs(2),
    )
    .await;
    wait_for_attachment(&released, |state| matches!(state, AttachmentState::Paused)).await;
    assert!(
        matches!(*kept.attachment().borrow(), AttachmentState::Attached),
        "{:?}",
        *kept.attachment().borrow()
    );
    let attachments = executables.path().join("remote-attachments");
    assert_eq!(lines(&attachments).len(), 2, "{:?}", lines(&attachments));

    released.set_visibility(TerminalVisibility::Shown);
    // The stub records an attachment before it reports the terminal ready.
    wait_for_attachment(&released, |state| {
        matches!(state, AttachmentState::Attached)
    })
    .await;
    assert_eq!(
        lines(&attachments).len(),
        3,
        "only the released tab attached again: {:?}",
        lines(&attachments)
    );
}
