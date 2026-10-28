#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

//! Drives tab terminals against a real server whose multiplexer and SSH are stub executables.

use std::path::Path;

use mimux_gui::tab_terminal::{AttachmentState, TabTerminal, TabTerminalEnd, TabTerminalEvent};
use mimux_models::{HostSession, RecentFilePath, RecentFiles, RemoteHost, SessionName};
use mimux_wire::terminal::{TerminalData, TerminalRejection, TerminalVisibility};
use support::{
    ATTACHED_PROGRAM, BACKGROUND_DEFAULT, Server, layout, screen, start_tab, wait_for_attachment,
    wait_for_file, wait_for_screen, write_executable,
};

mod support;

/// Records every invocation beside itself; `itest` exists and attaches to [`ATTACHED_PROGRAM`].
fn local_tmux(directory: &Path) {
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
  '-N -T sync set-option -w -t =itest: window-size smallest ; attach-session '*)
    ATTACHED=ATTACHED
    {ATTACHED_PROGRAM} ;;
  *) exit 64 ;;
esac
"#
        ),
    );
}

/// Lists `alpha` on `notebook` and attaches to [`ATTACHED_PROGRAM`], unless an `offline` file
/// beside it makes every connection fail as an unreachable host does. Activity scans find no
/// panes and activity observers fail, so neither counts as an attachment.
fn remote_ssh(directory: &Path) {
    write_executable(directory, "tmux", "#!/bin/sh\nexit 0\n");
    write_executable(
        directory,
        "ssh",
        &format!(
            r#"#!/bin/bash
for argument in "$@"; do remote="$argument"; done
test -f "$(dirname "$0")/offline" && {{ printf 'ssh: host unreachable\n' >&2; exit 255; }}
case "$remote" in
  *"'list-sessions'"*) printf 'alpha\n' ;;
  *"'list-panes'"*) ;;
  *"'-C' 'attach-session'"*) exit 255 ;;
  *"'attach-session'"*)
    ATTACHED=REMOTE_ATTACHED
    {ATTACHED_PROGRAM} ;;
  *) exit 64 ;;
esac
"#
        ),
    );
}

fn session(name: &str) -> SessionName {
    SessionName::try_new(name.to_owned()).unwrap()
}

fn input(text: &str) -> TerminalData {
    TerminalData::try_new(text.as_bytes().to_vec()).unwrap()
}

fn local_server() -> (tempfile::TempDir, Server) {
    let executables = tempfile::tempdir().unwrap();
    local_tmux(executables.path());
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
        tab.frame().with_frame(|frame| frame.background()),
        BACKGROUND_DEFAULT,
        "the engine starts with the configured colors"
    );

    tab.send_input(input("hello\n")).unwrap();
    wait_for_screen(&tab, "ECHO hello").await;

    tab.send_input(input("query\n")).unwrap();
    wait_for_screen(&tab, "ANSWER [?62;").await;

    tab.send_input(input("title\n")).unwrap();
    let mut program = tab.program();
    tokio::time::timeout(
        support::WAIT_MAX,
        program.wait_for(|program| program.title == "fixture title"),
    )
    .await
    .unwrap()
    .unwrap();
    tab.send_input(input("bell\n")).unwrap();
    assert_eq!(events.next().await, Some(TabTerminalEvent::Bell));

    tab.set_layout(layout(100, 30));
    let resized = tokio::time::timeout(support::WAIT_MAX, async {
        while !screen(&tab).contains("SIZE 30 100") {
            tab.send_input(input("size\n")).unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    })
    .await;
    assert!(resized.is_ok(), "{}", screen(&tab));
    assert_eq!(tab.frame().with_frame(|frame| frame.columns()), 100);

    tab.set_visibility(TerminalVisibility::Hidden);
    wait_for_file(&calls, "-f ignore-size\n").await;
    tab.set_visibility(TerminalVisibility::Shown);
    wait_for_file(&calls, "-f !ignore-size\n").await;

    tab.close();
    assert!(matches!(tab.finished().await, TabTerminalEnd::Closed));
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

    assert!(matches!(tab.finished().await, TabTerminalEnd::SessionEnded));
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

    let end = tab.finished().await;
    assert!(
        matches!(
            &end,
            TabTerminalEnd::Rejected(TerminalRejection::SessionNotFound { session_name })
                if session_name.as_ref() == "missing"
        ),
        "{end:?}"
    );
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

    wait_for_attachment(&tab, |state| {
        matches!(state, AttachmentState::Disconnected { .. })
    })
    .await;
    wait_for_attachment(&tab, |state| matches!(state, AttachmentState::Attached)).await;
    tab.send_input(input("after restart\n")).unwrap();
    wait_for_screen(&tab, "ECHO after restart").await;
    // A fresh multiplexer attachment starts from a blank screen.
    assert!(!screen(&tab).contains("before restart"), "{}", screen(&tab));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_local_tab_follows_the_recent_files_each_attachment_lists() {
    let (executables, mut server) = local_server();
    let files = tempfile::tempdir().unwrap();
    let note = files.path().join("invented-note.md");
    std::fs::write(&note, "# Invented note\n").unwrap();
    let (tab, _events) = start_tab(
        &server,
        HostSession::local(session("itest")),
        TerminalVisibility::Shown,
    )
    .await;
    wait_for_screen(&tab, "ATTACHED").await;
    assert!(tab.recent_files().borrow().is_empty());

    tab.send_input(input(&format!("{}\n", note.display())))
        .unwrap();
    wait_for_recent_files(&tab, |files| {
        files
            .iter()
            .map(RecentFilePath::as_path)
            .eq([note.as_path()])
    })
    .await;

    server.restart(executables.path());
    wait_for_attachment(&tab, |state| {
        matches!(state, AttachmentState::Disconnected { .. })
    })
    .await;
    assert_eq!(
        tab.recent_files().borrow().len(),
        1,
        "a lost attachment keeps the last list"
    );
    wait_for_attachment(&tab, |state| matches!(state, AttachmentState::Attached)).await;
    // The restarted server lost the session's history, so its first snapshot empties the list.
    wait_for_recent_files(&tab, RecentFiles::is_empty).await;
}

/// Waits until the tab's recent files satisfy `accept`.
async fn wait_for_recent_files(tab: &TabTerminal, accept: impl Fn(&RecentFiles) -> bool) {
    let mut recent_files = tab.recent_files();
    let reached = tokio::time::timeout(
        support::WAIT_MAX,
        recent_files.wait_for(|files| accept(files)),
    )
    .await
    .is_ok_and(|reached| reached.is_ok());
    assert!(
        reached,
        "the recent files stayed {:?}",
        *recent_files.borrow()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_remote_tab_survives_lost_connections_and_ends_when_detached() {
    let executables = tempfile::tempdir().unwrap();
    remote_ssh(executables.path());
    let server = Server::start(executables.path(), "[remote]\nhosts = [\"notebook\"]\n");
    let target = HostSession::remote(
        RemoteHost::try_new("notebook".to_owned()).unwrap(),
        session("alpha"),
    );
    let (tab, _events) = start_tab(&server, target, TerminalVisibility::Shown).await;
    wait_for_screen(&tab, "REMOTE_ATTACHED 24 80").await;
    tab.send_input(input("first\n")).unwrap();
    wait_for_screen(&tab, "ECHO first").await;

    let offline = executables.path().join("offline");
    std::fs::write(&offline, "").unwrap();
    tab.send_input(input("drop\n")).unwrap();
    wait_for_attachment(&tab, |state| {
        matches!(state, AttachmentState::Disconnected { .. })
    })
    .await;
    // Each attempt starts from a blank screen and shows why the host refused it.
    wait_for_screen(&tab, "ssh: host unreachable").await;
    assert!(!screen(&tab).contains("ECHO first"), "{}", screen(&tab));
    std::fs::remove_file(&offline).unwrap();
    tab.retry_now();
    wait_for_screen(&tab, "REMOTE_ATTACHED 24 80").await;
    tab.send_input(input("second\n")).unwrap();
    wait_for_screen(&tab, "ECHO second").await;

    tab.send_input(input("detach\n")).unwrap();
    assert!(matches!(tab.finished().await, TabTerminalEnd::SessionEnded));
}
