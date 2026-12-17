//! Runs sessions on a real herdr-core whose home, state, and socket live under the test's own
//! directory, across a server restart.

use std::{
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
    time::Duration,
};

use mimux_models::TerminalMultiplexer;
use mimux_wire::{
    pb::{
        DeleteTerminalSessionRequest, ListTerminalSessionsRequest,
        StartScratchTerminalSessionRequest,
        terminal_session_service_client::TerminalSessionServiceClient,
    },
    terminal::{AttachedTerminal, TerminalClientFrame, TerminalDimensions, TerminalServerFrame},
};

use super::{
    SocketEvent, TestWebTransport, collect_terminal_output, connect_named_terminal,
    next_server_frame, next_socket_event, open_named_terminal, send_client_frame,
    send_terminal_input, support,
};

/// Names the `hc` the test runs; without it the test searches `PATH`.
const HC_BINARY_ENVIRONMENT: &str = "MIMUX_HC_BINARY";

/// A server on herdr-core in the test's own directory. Dropping it stops that core, whose
/// terminals end with it.
pub(crate) struct HerdrCoreFixture {
    pub(crate) cwd: tempfile::TempDir,
    tools: tempfile::TempDir,
    hc: PathBuf,
}

impl HerdrCoreFixture {
    /// Prepares the fixture, or returns `None` when hc is not installed.
    pub(crate) fn new() -> Option<Self> {
        let hc = std::env::var_os(HC_BINARY_ENVIRONMENT)
            .map(PathBuf::from)
            .or_else(|| {
                std::env::split_paths(&std::env::var_os("PATH")?)
                    .map(|directory| directory.join("hc"))
                    .find(|candidate| candidate.is_file())
            });
        let Some(hc) = hc else {
            eprintln!("skipping herdr-core sessions: hc is not installed");
            return None;
        };
        let tools = tempfile::tempdir().unwrap();
        // The server starts sessions in a user scope; this one runs them in the test's own.
        let systemd_run = tools.path().join("systemd-run");
        std::fs::write(
            &systemd_run,
            "#!/bin/sh\nwhile [ \"$1\" != -- ]; do shift; done\nshift\nexec \"$@\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&systemd_run, std::fs::Permissions::from_mode(0o755)).unwrap();
        // Stands in for the user's systemd manager, whose desktop variables new terminals take.
        let busctl = tools.path().join("busctl");
        std::fs::write(
            &busctl,
            "#!/bin/sh\nprintf '%s' '{\"type\":\"as\",\"data\":[]}'\n",
        )
        .unwrap();
        std::fs::set_permissions(&busctl, std::fs::Permissions::from_mode(0o755)).unwrap();
        let cwd = tempfile::tempdir().unwrap();
        // As on a machine whose `shell` setting places each shell in Mimux's slice, the core runs
        // a configured shell through `systemd-run` whatever `SHELL` names; the server restarts the
        // core with the login shell's. Tests wait for the `$ ` prompt set here rather than the
        // box's default for `sh`.
        let configuration = cwd.path().join("xdg-config/herdr-core");
        std::fs::create_dir_all(&configuration).unwrap();
        std::fs::write(
            configuration.join("config.toml"),
            format!(
                "shell = [{:?}, \"--user\", \"--scope\", \"--\", \"/usr/bin/env\", \"PS1=$ \", \"/bin/sh\"]\n",
                systemd_run.display().to_string()
            ),
        )
        .unwrap();
        Some(Self { cwd, tools, hc })
    }

    /// The server's environment gives hc a runtime directory of its own, so hc starts its core
    /// as the server's descendant rather than as a service of the user's systemd manager.
    pub(crate) fn spawn_server(&self, port: u16) -> std::process::Child {
        support::migrate_data_home(&self.cwd.path().join("xdg-data"));
        support::server_command(self.cwd.path(), &[self.tools.path()])
            .args([
                "--port",
                &port.to_string(),
                "--interface",
                "127.0.0.1",
                "--mux",
                "herdr-core",
            ])
            .args(support::WEBTRANSPORT_PORT_EPHEMERAL_ARGS)
            .env(HC_BINARY_ENVIRONMENT, &self.hc)
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap()
    }

    /// Installs an executable `name` with `contents` where the server finds its tools.
    pub(crate) fn install_tool(&self, name: &str, contents: &str) {
        let path = self.tools.path().join(name);
        std::fs::write(&path, contents).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// An `hc` command on the server's core.
    pub(crate) fn hc(&self) -> std::process::Command {
        support::isolated_command(&self.hc, self.cwd.path(), &[])
    }

    fn home(&self) -> PathBuf {
        self.cwd.path().join("home")
    }
}

impl Drop for HerdrCoreFixture {
    fn drop(&mut self) {
        let _ = self.hc().args(["server", "stop"]).output();
    }
}

async fn session_names(
    terminal: &mut TerminalSessionServiceClient<support::Channel>,
) -> Vec<String> {
    terminal
        .list_terminal_sessions(ListTerminalSessionsRequest {})
        .await
        .unwrap()
        .into_inner()
        .session_names
}

pub(super) async fn output_until(ws: &mut TestWebTransport, expected: &str) -> String {
    let output = collect_terminal_output(ws, Duration::from_secs(10), |output| {
        String::from_utf8_lossy(output).contains(expected)
    })
    .await;
    let output = String::from_utf8_lossy(&output).into_owned();
    assert!(
        output.contains(expected),
        "expected {expected:?} in {output:?}"
    );
    output
}

fn shows_directory(output: &str, directory: &Path) -> bool {
    output.contains(directory.to_str().unwrap())
}

#[tokio::test]
async fn sessions_keep_running_across_a_server_restart_and_reattach_with_their_screen() {
    let Some(fixture) = HerdrCoreFixture::new() else {
        return;
    };
    let server = support::spawn_on_free_port(|port| fixture.spawn_server(port));
    let mut terminal = TerminalSessionServiceClient::new(support::connect(server.port()).await);
    let started = terminal
        .start_scratch_terminal_session(StartScratchTerminalSessionRequest {
            name_base: "work".to_owned(),
            host: None,
            directory: None,
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(started.session_name, "work");
    assert_eq!(session_names(&mut terminal).await, ["work"]);

    let mut ws = connect_named_terminal(server.port(), "work").await;
    send_terminal_input(&mut ws, b"pwd; echo before-$((6 * 7))\r".to_vec()).await;
    let shown = output_until(&mut ws, "before-42").await;
    assert!(shows_directory(&shown, &fixture.home()), "{shown:?}");
    send_client_frame(
        &mut ws,
        &TerminalClientFrame::Resize(TerminalDimensions::try_new(100, 30).unwrap()),
    )
    .await;
    // The resize reaches the program before the keys sent after it.
    send_terminal_input(&mut ws, b"stty size\r".to_vec()).await;
    output_until(&mut ws, "30 100").await;
    drop(ws);

    let server = server.restart(|port| fixture.spawn_server(port));
    let mut terminal = TerminalSessionServiceClient::new(support::connect(server.port()).await);
    assert_eq!(session_names(&mut terminal).await, ["work"]);
    let mut ws = connect_named_terminal(server.port(), "work").await;
    output_until(&mut ws, "before-42").await;
    send_terminal_input(&mut ws, b"echo after-$((6 * 7))\r".to_vec()).await;
    output_until(&mut ws, "after-42").await;
    drop(ws);

    terminal
        .delete_terminal_session(DeleteTerminalSessionRequest {
            session_name: "work".to_owned(),
            host: None,
        })
        .await
        .unwrap();
    assert_eq!(session_names(&mut terminal).await, Vec::<String>::new());
}

#[tokio::test]
async fn sessions_reach_the_server_that_started_them() {
    let Some(fixture) = HerdrCoreFixture::new() else {
        return;
    };
    let server = support::spawn_on_free_port(|port| fixture.spawn_server(port));
    TerminalSessionServiceClient::new(support::connect(server.port()).await)
        .start_scratch_terminal_session(StartScratchTerminalSessionRequest {
            name_base: "work".to_owned(),
            host: None,
            directory: None,
        })
        .await
        .unwrap();

    let mut ws = connect_named_terminal(server.port(), "work").await;
    send_terminal_input(&mut ws, b"echo port-${MIMUX_PORT-unset}\r".to_vec()).await;
    output_until(&mut ws, &format!("port-{}", server.port())).await;
}

/// Waits until the stream reports that it shows `expected`, returning the output it passed
/// over, which can hold the start of the shown terminal's paint.
pub(super) async fn attached_until(
    ws: &mut TestWebTransport,
    expected: AttachedTerminal,
) -> Vec<u8> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    let mut passed = Vec::new();
    loop {
        let wait = deadline.saturating_duration_since(tokio::time::Instant::now());
        let event = next_socket_event(ws, wait).await;
        let failure = match event {
            SocketEvent::Frame(TerminalServerFrame::Attached(attached)) if attached == expected => {
                return passed;
            }
            SocketEvent::Frame(TerminalServerFrame::Output(data)) => {
                passed.extend_from_slice(data.as_bytes());
                continue;
            }
            SocketEvent::Frame(_) => continue,
            SocketEvent::InvalidFrame(error) => format!("sent an invalid frame: {error}"),
            SocketEvent::Closed => "closed".to_owned(),
            SocketEvent::TimedOut => "timed out".to_owned(),
        };
        assert!(
            failure.is_empty(),
            "the stream {failure} before showing {expected:?}"
        );
    }
}

#[tokio::test]
async fn alt_w_shows_the_sessions_scratch_and_tells_the_viewer() {
    let Some(fixture) = HerdrCoreFixture::new() else {
        return;
    };
    let server = support::spawn_on_free_port(|port| fixture.spawn_server(port));
    let mut terminal = TerminalSessionServiceClient::new(support::connect(server.port()).await);
    terminal
        .start_scratch_terminal_session(StartScratchTerminalSessionRequest {
            name_base: "work".to_owned(),
            host: None,
            directory: None,
        })
        .await
        .unwrap();
    let mut ws = open_named_terminal(server.port(), "work").await;
    let hello = next_server_frame(&mut ws).await;
    assert!(
        matches!(
            hello,
            TerminalServerFrame::Hello {
                multiplexer: Some(TerminalMultiplexer::HerdrCore),
                ..
            }
        ),
        "{hello:?}"
    );
    send_terminal_input(&mut ws, b"echo session-$((6 * 7))\r".to_vec()).await;
    output_until(&mut ws, "session-42").await;

    send_terminal_input(&mut ws, b"\x1bw".to_vec()).await;
    attached_until(&mut ws, AttachedTerminal::SCRATCH).await;
    send_terminal_input(&mut ws, b"pwd; echo scratch-$((6 * 7))\r".to_vec()).await;
    let shown = output_until(&mut ws, "scratch-42").await;
    assert!(shows_directory(&shown, &fixture.home()), "{shown:?}");
    let mut sessions = session_names(&mut terminal).await;
    sessions.sort();
    assert_eq!(sessions, ["scratch-work", "work"]);

    send_terminal_input(&mut ws, b"\x1bw".to_vec()).await;
    let passed = attached_until(&mut ws, AttachedTerminal::Session).await;
    // The session's repaint shows its history.
    if !String::from_utf8_lossy(&passed).contains("session-42") {
        output_until(&mut ws, "session-42").await;
    }
}

/// Writes a program named `name` that reads the number of bytes its argument names in raw mode
/// and prints them in hex after `got-`, once it prints `ready`.
#[cfg(target_os = "linux")]
fn key_probe(directory: &Path, name: &str) -> PathBuf {
    let probe = directory.join(name);
    std::fs::write(
        &probe,
        "#!/bin/sh\nstty raw -echo\nprintf 'ready\\r\\n'\n\
         received=$(dd bs=1 count=\"$1\" 2>/dev/null | od -An -tx1 | tr -d ' \\n')\n\
         stty sane\nprintf 'got-%s\\n' \"$received\"\n",
    )
    .unwrap();
    std::fs::set_permissions(&probe, std::fs::Permissions::from_mode(0o755)).unwrap();
    probe
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn ctrl_q_quits_the_foreground_agent_and_reaches_other_programs() {
    let Some(fixture) = HerdrCoreFixture::new() else {
        return;
    };
    let probes = tempfile::tempdir().unwrap();
    let server = support::spawn_on_free_port(|port| fixture.spawn_server(port));
    let mut terminal = TerminalSessionServiceClient::new(support::connect(server.port()).await);
    terminal
        .start_scratch_terminal_session(StartScratchTerminalSessionRequest {
            name_base: "work".to_owned(),
            host: None,
            directory: None,
        })
        .await
        .unwrap();
    let mut ws = connect_named_terminal(server.port(), "work").await;
    let kitty_press = b"\x1b[113;5u".as_slice();
    let kitty_release = b"\x1b[113;5:3u".as_slice();

    for (program, byte_count, frames, expected) in [
        ("other", 1, vec![b"\x11".as_slice()], "got-11"),
        ("codex", 1, vec![b"\x11"], "got-04"),
        ("claude", 3, vec![b"\x11"], "got-030404"),
        // Ctrl+D as the kitty keyboard protocol writes it, then `x`: the release is swallowed.
        (
            "codex",
            9,
            vec![kitty_press, kitty_release, b"x"],
            "got-1b5b3130303b357578",
        ),
        // Ctrl+Q's press and release, then `x`.
        (
            "other",
            19,
            vec![kitty_press, kitty_release, b"x"],
            "got-1b5b3131333b35751b5b3131333b353a337578",
        ),
    ] {
        let probe = key_probe(probes.path(), program);
        let command = format!("{} {byte_count}\r", probe.display());
        send_terminal_input(&mut ws, command.into_bytes()).await;
        output_until(&mut ws, "ready").await;
        for frame in frames {
            send_terminal_input(&mut ws, frame.to_vec()).await;
        }
        output_until(&mut ws, expected).await;
    }
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_session_starts_without_the_core_starters_multiplexer_pane() {
    let Some(fixture) = HerdrCoreFixture::new() else {
        return;
    };
    let started = fixture
        .hc()
        .env("TMUX", "/tmp/tmux-test/default,1,2")
        .env("TMUX_PANE", "%2")
        .args(["run", "--bg", "--name", "starter", "--", "sleep", "600"])
        .output()
        .unwrap();
    assert!(started.status.success(), "{started:?}");
    let server = support::spawn_on_free_port(|port| fixture.spawn_server(port));
    let mut terminal = TerminalSessionServiceClient::new(support::connect(server.port()).await);

    terminal
        .start_scratch_terminal_session(StartScratchTerminalSessionRequest {
            name_base: "work".to_owned(),
            host: None,
            directory: None,
        })
        .await
        .unwrap();

    let record = fixture
        .hc()
        .args(["get", "work", "--json"])
        .output()
        .unwrap();
    let record: serde_json::Value = serde_json::from_slice(&record.stdout).unwrap();
    let environment = std::fs::read(format!("/proc/{}/environ", record["pid"])).unwrap();
    let names = environment
        .split(|byte| *byte == 0)
        .filter_map(|entry| entry.split(|byte| *byte == b'=').next())
        .collect::<Vec<_>>();
    assert!(!names.contains(&&b"TMUX"[..]));
    assert!(!names.contains(&&b"TMUX_PANE"[..]));
    assert_eq!(
        session_names(&mut terminal).await,
        ["starter", "work"],
        "the starter's terminal kept running"
    );
}

/// The session's screen once it shows a line equal to `expected`, failing after a bounded wait.
async fn screen_line(
    terminal: &mut TerminalSessionServiceClient<support::Channel>,
    session: &str,
    expected: &str,
) -> String {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    loop {
        let screen = terminal
            .capture_terminal_session(mimux_wire::pb::CaptureTerminalSessionRequest {
                session_name: session.to_owned(),
                ..mimux_wire::pb::CaptureTerminalSessionRequest::default()
            })
            .await
            .unwrap()
            .into_inner()
            .text;
        if screen.lines().any(|line| line == expected) {
            return screen;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "{session} showed no line {expected:?}: {screen:?}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// A server on `fixture`'s core with a scratch session `work`, and the number of its terminal
/// and the core's socket as the pane listing names them, once its shell shows a prompt.
async fn listed_work_session(
    fixture: &HerdrCoreFixture,
) -> (
    support::ServerProcess,
    TerminalSessionServiceClient<support::Channel>,
    u32,
    String,
) {
    let server = support::spawn_on_free_port(|port| fixture.spawn_server(port));
    let mut terminal = TerminalSessionServiceClient::new(support::connect(server.port()).await);
    terminal
        .start_scratch_terminal_session(StartScratchTerminalSessionRequest {
            name_base: "work".to_owned(),
            host: None,
            directory: None,
        })
        .await
        .unwrap();
    let listing = terminal
        .list_terminal_panes(mimux_wire::pb::ListTerminalPanesRequest { host: None })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(listing.tmux_socket_path, None);
    let socket = listing.herdr_core_socket_path.unwrap();
    assert_eq!(
        Path::new(&socket),
        fixture
            .cwd
            .path()
            .join("xdg-runtime/herdr-core/default.sock")
    );
    assert_eq!(listing.sessions.len(), 1, "one session runs");
    let session = &listing.sessions[0];
    assert_eq!(session.session_name, "work");
    assert_eq!(session.panes.len(), 1, "a herdr-core session has one pane");
    assert!(session.panes[0].active);
    let pane = session.panes[0].pane_id;
    screen_line(&mut terminal, "work", "$").await;
    (server, terminal, pane, socket)
}

#[tokio::test]
async fn pane_tools_read_type_and_run_in_herdr_core_terminals() {
    use mimux_wire::pb::{self, run_terminal_command_request::Target};

    let Some(fixture) = HerdrCoreFixture::new() else {
        return;
    };
    let (_server, mut terminal, pane, _) = listed_work_session(&fixture).await;
    let run = |target: Target, command: &str| pb::RunTerminalCommandRequest {
        target: Some(target),
        command: command.to_owned(),
        posix_shell_required: true,
        ..pb::RunTerminalCommandRequest::default()
    };

    let ran = terminal
        .run_terminal_command(run(
            Target::SessionName("work".to_owned()),
            "echo ran-$((6 * 7))",
        ))
        .await
        .unwrap()
        .into_inner();
    assert_eq!((ran.pane_id, ran.created), (pane, false));
    screen_line(&mut terminal, "work", "ran-42").await;
    terminal
        .send_terminal_input(pb::SendTerminalInputRequest {
            session_name: "work".to_owned(),
            text: Some("echo sent-$((6 * 7))".to_owned()),
            submit: true,
            ..pb::SendTerminalInputRequest::default()
        })
        .await
        .unwrap();
    screen_line(&mut terminal, "work", "sent-42").await;
    // As the Ask window starts each conversation.
    let asked = terminal
        .run_terminal_command(run(
            Target::ScratchNameBase("ask".to_owned()),
            "echo asked-$((6 * 7))",
        ))
        .await
        .unwrap()
        .into_inner();
    assert_eq!((asked.session_name.as_str(), asked.created), ("ask", true));
    screen_line(&mut terminal, "ask", "asked-42").await;
}

/// Whether `session`'s pane waits at its shell, as the server lists it now.
async fn waits_at_shell(
    terminal: &mut TerminalSessionServiceClient<support::Channel>,
    session: &str,
) -> bool {
    terminal
        .list_terminal_panes(mimux_wire::pb::ListTerminalPanesRequest { host: None })
        .await
        .unwrap()
        .into_inner()
        .sessions
        .iter()
        .find(|listed| listed.session_name == session)
        .is_some_and(|listed| listed.panes.iter().all(|pane| pane.foreground_shell))
}

#[tokio::test]
async fn a_projects_command_goes_into_the_idle_session_it_names_and_otherwise_a_new_one() {
    use mimux_wire::pb::{
        self, project_service_client::ProjectServiceClient, run_terminal_command_request::Target,
    };

    let Some(fixture) = HerdrCoreFixture::new() else {
        return;
    };
    let server = support::spawn_on_free_port(|port| fixture.spawn_server(port));
    let channel = support::connect(server.port()).await;
    let work = fixture.cwd.path().join("WRK");
    std::fs::create_dir(&work).unwrap();
    ProjectServiceClient::new(channel.clone())
        .create_project(support::create_project_request(&support::new_project(
            "WRK", "WRK", &work, "work",
        )))
        .await
        .unwrap();
    let mut terminal = TerminalSessionServiceClient::new(channel);
    let run = |idle_session: Option<&str>, command: &str| pb::RunTerminalCommandRequest {
        target: Some(Target::ProjectId("WRK".to_owned())),
        command: command.to_owned(),
        posix_shell_required: true,
        idle_session_name: idle_session.map(str::to_owned),
        ..pb::RunTerminalCommandRequest::default()
    };

    // A new terminal's shell reads as the one `systemd-run` starts before herdr-core samples it.
    let first = terminal
        .run_terminal_command(run(Some("work"), "echo first-$((6 * 7))"))
        .await
        .unwrap()
        .into_inner();
    assert_eq!((first.session_name.as_str(), first.created), ("work", true));
    screen_line(&mut terminal, "work", "first-42").await;

    let again = terminal
        .run_terminal_command(run(Some("work"), "echo again-$((6 * 7))"))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(
        (again.session_name.as_str(), again.created),
        ("work", false)
    );
    screen_line(&mut terminal, "work", "again-42").await;

    terminal
        .run_terminal_command(pb::RunTerminalCommandRequest {
            target: Some(Target::SessionName("work".to_owned())),
            command: "sleep 30".to_owned(),
            ..pb::RunTerminalCommandRequest::default()
        })
        .await
        .unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while waits_at_shell(&mut terminal, "work").await {
        assert!(
            std::time::Instant::now() < deadline,
            "work still waits at its shell"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let busy = terminal
        .run_terminal_command(run(Some("work"), "echo busy-$((6 * 7))"))
        .await
        .unwrap()
        .into_inner();
    assert_eq!((busy.session_name.as_str(), busy.created), ("work-1", true));
    screen_line(&mut terminal, "work-1", "busy-42").await;

    let refused = terminal
        .run_terminal_command(pb::RunTerminalCommandRequest {
            target: Some(Target::SessionName("work-1".to_owned())),
            ..run(Some("work-1"), "true")
        })
        .await
        .unwrap_err();
    assert_eq!(refused.code(), tonic::Code::InvalidArgument);
}

/// The revision of the first local agent once it waits in session `work`.
async fn waiting_in_work(port: u16) -> mimux_models::agents::AgentActivityRevision {
    use mimux_wire::pb;

    let mut stream = support::open_stream(
        port,
        pb::stream_open::Request::Agents(pb::WatchAgentsRequest {
            local_only: true,
            changes: true,
            ..pb::WatchAgentsRequest::default()
        }),
    )
    .await;
    let mut followed = None;
    let waiting = |snapshot: &mimux_models::agents::AgentsSnapshot| {
        let agent = snapshot.local.as_slice().first()?;
        let named = agent.session.as_ref() == "work";
        let waits = matches!(
            agent.activity,
            mimux_models::agents::AgentActivity::Waiting(_)
        );
        (named && waits).then_some(agent.activity_revision)
    };
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let response: pb::WatchAgentsResponse = stream.message().await.unwrap().unwrap();
            let snapshot = mimux_wire::agents::follow_agents(followed.as_ref(), response).unwrap();
            if let Some(revision) = waiting(&snapshot) {
                return revision;
            }
            followed = Some(snapshot);
        }
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn agents_report_from_herdr_core_terminals_and_take_answers_there() {
    use mimux_models::{
        agents::{
            AgentAnswer, AgentConversationId, AgentEvent, AgentHarness, AgentReport,
            AgentSessionStartSource, AgentStep, AgentTaskIds, AgentThreadKey, AgentTime,
            AgentToolName,
        },
        terminal_activity::TerminalPaneId,
    };
    use mimux_wire::{
        agents::{AgentAnswerRequest, session_environment::AgentReportPanes},
        pb::{self, agent_service_client::AgentServiceClient},
    };

    let Some(fixture) = HerdrCoreFixture::new() else {
        return;
    };
    let (server, mut terminal, pane, socket) = listed_work_session(&fixture).await;
    let mut agents = AgentServiceClient::new(support::connect(server.port()).await);
    let thread = AgentThreadKey {
        harness: AgentHarness::ClaudeCode,
        conversation: AgentConversationId::try_new("conversation-1".to_owned()).unwrap(),
    };
    let report = |at: i64, pane: AgentReportPanes, event: AgentEvent| {
        pb::ReportAgentEventRequest::from(&AgentReport {
            thread: thread.clone(),
            pane,
            observed_at: AgentTime::from_unix_micros(at),
            tasks: AgentTaskIds::default(),
            claude_home: None,
            working_directory: None,
            event,
        })
    };
    let from_tmux = agents
        .report_agent_event(report(
            1,
            AgentReportPanes::tmux("/tmp/tmux-1000/default", TerminalPaneId::new(pane)),
            AgentEvent::SessionStarted(AgentSessionStartSource::Other),
        ))
        .await;
    assert_eq!(
        from_tmux.unwrap_err().code(),
        tonic::Code::FailedPrecondition
    );
    let in_terminal = AgentReportPanes::herdr_core(socket, TerminalPaneId::new(pane));
    let permission = AgentStep {
        tool: AgentToolName::from_text("Bash").unwrap(),
        summary: None,
    };
    for (at, event) in [
        (
            1,
            AgentEvent::SessionStarted(AgentSessionStartSource::Other),
        ),
        (2, AgentEvent::PromptSubmitted),
        (3, AgentEvent::PermissionRequested(permission)),
    ] {
        agents
            .report_agent_event(report(at, in_terminal.clone(), event))
            .await
            .unwrap();
    }
    let revision = waiting_in_work(server.port()).await;

    agents
        .answer_agent(pb::AnswerAgentRequest::from(&AgentAnswerRequest {
            host: None,
            thread,
            revision,
            answer: AgentAnswer::AllowOnce,
        }))
        .await
        .unwrap();
    screen_line(&mut terminal, "work", "$ 1").await;
}

async fn expect_grid(ws: &mut TestWebTransport, expected: TerminalDimensions) {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let TerminalServerFrame::Resize(size) = next_server_frame(ws).await {
                assert_eq!(size, expected);
                return;
            }
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn viewers_follow_the_typing_viewers_grid_before_repaint_and_replies_leave_it_alone() {
    let Some(fixture) = HerdrCoreFixture::new() else {
        return;
    };
    let server = support::spawn_on_free_port(|port| fixture.spawn_server(port));
    let mut terminal = TerminalSessionServiceClient::new(support::connect(server.port()).await);
    terminal
        .start_scratch_terminal_session(StartScratchTerminalSessionRequest {
            name_base: "work".to_owned(),
            host: None,
            directory: None,
        })
        .await
        .unwrap();
    let wide = super::terminal_dimensions();
    let narrow = TerminalDimensions::try_new(50, 18).unwrap();
    let mut desktop = connect_named_terminal(server.port(), "work").await;
    expect_grid(&mut desktop, wide).await;
    send_terminal_input(&mut desktop, b"echo marker-$((6 * 7))\r".to_vec()).await;
    output_until(&mut desktop, "marker-42").await;
    let mut second = connect_named_terminal(server.port(), "work").await;
    expect_grid(&mut second, wide).await;
    send_client_frame(&mut second, &TerminalClientFrame::Resize(narrow)).await;
    expect_grid(&mut desktop, narrow).await;
    output_until(&mut desktop, "marker-42").await;
    expect_grid(&mut second, narrow).await;

    let reply = mimux_wire::terminal::TerminalData::try_new(b"stty size\r".as_slice()).unwrap();
    send_client_frame(&mut desktop, &TerminalClientFrame::AutomaticInput(reply)).await;
    output_until(&mut second, "18 50").await;
    send_terminal_input(&mut desktop, b"stty size\r".to_vec()).await;
    expect_grid(&mut second, wide).await;
    output_until(&mut second, "40 120").await;
}

#[tokio::test]
async fn a_visible_phone_keeps_the_grid_through_desktop_attach_typing_and_resize() {
    use mimux_wire::terminal::{
        TerminalHello, TerminalTarget, TerminalView, TerminalVisibility, encode_terminal_hello,
    };
    let Some(fixture) = HerdrCoreFixture::new() else {
        return;
    };
    let server = support::spawn_on_free_port(|port| fixture.spawn_server(port));
    let mut terminal = TerminalSessionServiceClient::new(support::connect(server.port()).await);
    terminal
        .start_scratch_terminal_session(StartScratchTerminalSessionRequest {
            name_base: "work".to_owned(),
            host: None,
            directory: None,
        })
        .await
        .unwrap();
    let narrow = TerminalDimensions::try_new(50, 18).unwrap();
    let wide = TerminalDimensions::try_new(104, 32).unwrap();
    let hello = encode_terminal_hello(&TerminalHello {
        target: TerminalTarget::Named(mimux_models::HostSession::local(super::session_name(
            "work",
        ))),
        dimensions: narrow,
        phone: true,
        resize_notifications: true,
        visibility: TerminalVisibility::Shown,
        output_cadence: None,
        held_recent_files: None,
    });
    let request = mimux_wire::pb::stream_open::Request::Terminal(hello);
    let mut phone = TestWebTransport::new(support::open_stream(server.port(), request).await);
    expect_grid(&mut phone, narrow).await;
    let mut desktop = connect_named_terminal(server.port(), "work").await;
    expect_grid(&mut desktop, narrow).await;
    send_client_frame(&mut desktop, &TerminalClientFrame::Resize(wide)).await;
    send_terminal_input(&mut desktop, b"stty size\r".to_vec()).await;
    output_until(&mut desktop, "18 50").await;
    for (index, view) in [TerminalView::Hidden, TerminalView::Withheld]
        .into_iter()
        .enumerate()
    {
        send_client_frame(&mut phone, &TerminalClientFrame::Visibility(view)).await;
        expect_grid(&mut desktop, wide).await;
        send_client_frame(
            &mut phone,
            &TerminalClientFrame::Visibility(TerminalView::Shown),
        )
        .await;
        expect_grid(&mut desktop, narrow).await;
        send_terminal_input(
            &mut desktop,
            format!("printf 'round{index}-'; stty size\r").into_bytes(),
        )
        .await;
        output_until(&mut desktop, &format!("round{index}-18 50")).await;
    }
    drop(phone);
    expect_grid(&mut desktop, wide).await;
}
