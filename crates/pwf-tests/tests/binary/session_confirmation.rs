#![cfg(unix)]

#[cfg(target_os = "linux")]
use expectrl::Expect;

use crate::support::{SessionFixture, assert_failure, task_id, task_json};

#[test]
#[cfg(target_os = "linux")]
fn confirmation_shows_cli_overrides_of_the_session_settings() -> anyhow::Result<()> {
    let fixture = SessionFixture::new()?;
    let config = fixture.database.write_user_config("")?;
    std::fs::write(
        config.with_file_name("session.toml"),
        "agent = 'claude'\nmodel = 'opus'\neffort = 'xhigh'\n",
    )?;
    let mut command = fixture.database.command();
    command
        .args(["session", "foo1"])
        .args([
            "--agent",
            "codex",
            "--model",
            "custom-model",
            "--effort",
            "low",
        ])
        .env("PATH", &fixture.child_path)
        .env("NO_COLOR", "1");
    let mut session = expectrl::Session::spawn(command)?;
    session.set_expect_timeout(Some(std::time::Duration::from_secs(10)));
    session.expect("Agent")?;
    session.expect("codex")?;
    session.expect("Model")?;
    session.expect("custom-model")?;
    session.expect("Effort")?;
    session.expect("low")?;
    session.expect("(y/n)")?;
    session.send("n")?;
    session.expect(expectrl::Eof)?;
    assert!(matches!(
        session.get_process().wait()?,
        expectrl::process::unix::WaitStatus::Exited(_, 0)
    ));
    Ok(())
}

#[test]
#[cfg(target_os = "linux")]
fn accepted_session_keeps_the_settings_shown_before_confirmation() -> anyhow::Result<()> {
    let fixture = SessionFixture::new()?;
    fixture.install_claude()?;
    let config = fixture
        .database
        .write_user_config("")?
        .with_file_name("session.toml");
    std::fs::write(
        &config,
        "agent = 'claude'\nmodel = 'opus'\neffort = 'xhigh'\n[snippets]\ng = 'grill me.'\nr = 'review first.'\n",
    )?;
    let log = fixture.directory().join("confirmed-claude.log");
    let mut command = fixture.database.command();
    command
        .args(["session", "foo1", "-w:g,r"])
        .env("PATH", &fixture.child_path)
        .env("CLAUDE_STUB_LOG", &log)
        .env("NO_COLOR", "1");
    let mut session = expectrl::Session::spawn(command)?;
    session.set_expect_timeout(Some(std::time::Duration::from_secs(10)));
    session.expect("Agent")?;
    session.expect("claude")?;
    session.expect("Model")?;
    session.expect("opus")?;
    session.expect("Effort")?;
    session.expect("xhigh")?;
    session.expect("Prompt prefix")?;
    session.expect("no")?;
    session.expect("Snippets")?;
    session.expect("g  grill me.")?;
    session.expect("r  review first.")?;
    session.expect("(y/n)")?;
    std::fs::write(
        &config,
        "agent = 'codex'\nmodel = 'another-model'\neffort = 'low'\n",
    )?;
    session.send("y")?;
    session.expect(expectrl::Eof)?;
    assert!(matches!(
        session.get_process().wait()?,
        expectrl::process::unix::WaitStatus::Exited(_, 0)
    ));
    let launched = std::fs::read_to_string(log)?;
    assert!(
        launched.contains("arg=--model\0arg=opus\0arg=--effort\0arg=xhigh\0"),
        "{launched:?}"
    );
    assert!(
        launched
            .contains("<pwf_session_context>\ngrill me.\n\nreview first.\n</pwf_session_context>"),
        "{launched:?}"
    );
    Ok(())
}

#[test]
#[cfg(target_os = "linux")]
fn declined_pushed_prompt_leaves_the_task_unchanged_and_does_not_dispatch() {
    let fixture = SessionFixture::new().unwrap();
    let task_before = task_json(&fixture.database, &task_id("FOO-0001").unwrap()).unwrap();

    let mut command = fixture.database.command();
    command
        .args([
            "session",
            "--id",
            "FOO-0001",
            "--agent",
            "claude",
            "--effort",
            "xhigh",
            "--push-prompt",
            "declined context",
        ])
        .env("PATH", &fixture.child_path)
        .env("NO_COLOR", "1");

    let mut session = expectrl::Session::spawn(command).unwrap();
    session.set_expect_timeout(Some(std::time::Duration::from_secs(10)));
    let before_dialog = session.expect("Effort").unwrap();
    session.expect("xhigh").unwrap();
    session.expect("Prompt prefix").unwrap();
    session.expect("yes").unwrap();
    session.expect("(y/n)").unwrap();
    session.expect("yes").unwrap();
    session.send("n").unwrap();
    let after_answer = session.expect(expectrl::Eof).unwrap();
    assert!(matches!(
        session.get_process().wait().unwrap(),
        expectrl::process::unix::WaitStatus::Exited(_, 0)
    ));
    for output in [before_dialog.before(), after_answer.before()] {
        assert!(
            !String::from_utf8_lossy(output).contains("inline..."),
            "a declined session must not announce a launch"
        );
    }

    assert_eq!(
        task_json(&fixture.database, &task_id("FOO-0001").unwrap()).unwrap(),
        task_before
    );
}

#[test]
#[cfg(target_os = "linux")]
fn a_lost_server_cancels_the_open_prompt_and_restores_the_terminal() -> anyhow::Result<()> {
    let mut fixture = SessionFixture::new()?;
    let mut command = fixture.database.command();
    command
        .args(["session", "foo1", "--agent", "claude"])
        .env("PATH", &fixture.child_path)
        .env("NO_COLOR", "1");
    let mut session = expectrl::Session::spawn(command)?;
    session.set_expect_timeout(Some(std::time::Duration::from_secs(10)));
    session.expect("(y/n)")?;
    let raw_input_deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while terminal_reads_lines(&session)? {
        anyhow::ensure!(
            std::time::Instant::now() < raw_input_deadline,
            "the prompt never took raw input"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }

    fixture.database.stop_server();

    session.expect("pwf-server did not answer")?;
    session.expect(expectrl::Eof)?;
    assert!(matches!(
        session.get_process().wait()?,
        expectrl::process::unix::WaitStatus::Exited(_, 69)
    ));
    assert!(
        terminal_reads_lines(&session)?,
        "the abandoned prompt left the terminal in raw mode"
    );
    Ok(())
}

/// Ends every dispatch right after its preflight, as a server that starts stopping during planning
/// does, so the prompt is abandoned while its thread is still starting.
#[cfg(target_os = "linux")]
struct EndingSessionService;

#[cfg(target_os = "linux")]
#[tonic::async_trait]
impl pwf_client::pb::session_service_server::SessionService for EndingSessionService {
    type DispatchSessionStream = std::pin::Pin<
        Box<
            dyn tokio_stream::Stream<
                    Item = Result<pwf_client::pb::DispatchSessionResponse, tonic::Status>,
                > + Send,
        >,
    >;

    async fn plan_session(
        &self,
        _request: tonic::Request<pwf_client::pb::PlanSessionRequest>,
    ) -> Result<tonic::Response<pwf_client::pb::PlanSessionResponse>, tonic::Status> {
        Err(tonic::Status::unimplemented("not used"))
    }

    async fn dispatch_session(
        &self,
        _request: tonic::Request<tonic::Streaming<pwf_client::pb::DispatchSessionRequest>>,
    ) -> Result<tonic::Response<Self::DispatchSessionStream>, tonic::Status> {
        use pwf_client::pb;

        let preflight = pb::DispatchSessionResponse {
            value: Some(pb::dispatch_session_response::Value::Preflight(
                pb::SessionDispatchPreflight {
                    confirmation: Some(pb::DispatchConfirmation {
                        tasks: vec![pb::SessionTaskHeading {
                            id: "FOO-0001".to_string(),
                            title: "do the thing".to_string(),
                        }],
                        resolved_agent: Some(pb::ResolvedAgent {
                            agent: pb::Agent::Claude.into(),
                            program: "pwf-test-agent".to_string(),
                            effort: pb::SessionEffort::High.into(),
                            ..Default::default()
                        }),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            )),
        };
        let mut response = tonic::Response::new(Box::pin(tokio_stream::iter([
            Ok(preflight),
            Err(tonic::Status::unavailable("pwf-server is stopping")),
        ])) as Self::DispatchSessionStream);
        response.metadata_mut().insert(
            "pwf-server-version",
            tonic::metadata::MetadataValue::from_static(env!("CARGO_PKG_VERSION")),
        );
        Ok(response)
    }

    async fn get_session_setup(
        &self,
        _request: tonic::Request<pwf_client::pb::GetSessionSetupRequest>,
    ) -> Result<tonic::Response<pwf_client::pb::GetSessionSetupResponse>, tonic::Status> {
        Err(tonic::Status::unimplemented("not used"))
    }

    async fn report_session_setup_started(
        &self,
        _request: tonic::Request<pwf_client::pb::ReportSessionSetupStartedRequest>,
    ) -> Result<tonic::Response<pwf_client::pb::ReportSessionSetupStartedResponse>, tonic::Status>
    {
        Err(tonic::Status::unimplemented("not used"))
    }

    async fn report_session_setup_finished(
        &self,
        _request: tonic::Request<pwf_client::pb::ReportSessionSetupFinishedRequest>,
    ) -> Result<tonic::Response<pwf_client::pb::ReportSessionSetupFinishedResponse>, tonic::Status>
    {
        Err(tonic::Status::unimplemented("not used"))
    }
}

/// Serves `EndingSessionService` until the process ends and returns once it listens.
#[cfg(target_os = "linux")]
fn serve_ending_session_service(runtime_directory: std::path::PathBuf) -> anyhow::Result<()> {
    let (listening, ready) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async move {
            let endpoint = mimux_local_transport::LocalEndpoint::from_runtime_directory(
                runtime_directory,
                crate::support::SERVER_PORT,
            )
            .unwrap();
            let listener = mimux_local_transport::LocalListener::bind(
                &endpoint,
                std::time::Duration::from_secs(5),
            )
            .await
            .unwrap();
            let (incoming, _ownership) = listener.into_parts();
            listening.send(()).unwrap();
            tonic::transport::Server::builder()
                .add_service(
                    pwf_client::pb::session_service_server::SessionServiceServer::new(
                        EndingSessionService,
                    ),
                )
                .serve_with_incoming(incoming)
                .await
                .unwrap();
        });
    });
    ready.recv_timeout(std::time::Duration::from_secs(10))?;
    Ok(())
}

#[cfg(target_os = "linux")]
fn assert_cursor_left_visible(terminal_output: &[u8]) {
    let last_position = |sequence: &[u8]| {
        terminal_output
            .windows(sequence.len())
            .rposition(|window| window == sequence)
    };
    assert!(
        last_position(b"\x1b[?25h") >= last_position(b"\x1b[?25l"),
        "the cursor stayed hidden: {:?}",
        String::from_utf8_lossy(terminal_output)
    );
}

#[test]
#[cfg(target_os = "linux")]
fn a_stream_ending_right_after_the_preflight_leaves_the_terminal_as_it_was() -> anyhow::Result<()> {
    let directory = tempfile::TempDir::new()?;
    let runtime_directory = directory.path().join("runtime");
    serve_ending_session_service(runtime_directory.clone())?;
    let mut command = crate::support::command();
    command
        .args(["session", "foo1", "--agent", "claude"])
        .env("MIMUX_RUNTIME_DIR", &runtime_directory)
        .env("HOME", directory.path())
        .env("XDG_CONFIG_HOME", directory.path().join("config"));
    let mut session = expectrl::Session::spawn(command)?;
    session.set_expect_timeout(Some(std::time::Duration::from_secs(10)));

    let output = session.expect(expectrl::Eof)?;
    let status = session.get_process().wait()?;

    let shown = String::from_utf8_lossy(output.as_bytes());
    let Some((_, after_error)) = shown.split_once("pwf-server is stopping") else {
        anyhow::bail!("the server's status was not reported ({status:?}): {shown:?}");
    };
    assert!(
        !after_error.contains("Confirm session dispatch"),
        "the dialog appeared after the error: {shown:?}"
    );
    assert_cursor_left_visible(output.as_bytes());
    assert!(
        matches!(status, expectrl::process::unix::WaitStatus::Exited(_, 69)),
        "{status:?}: {shown:?}"
    );
    assert!(
        terminal_reads_lines(&session)?,
        "the abandoned prompt left the terminal in raw mode: {shown:?}"
    );
    Ok(())
}

#[test]
#[cfg(target_os = "linux")]
fn ctrl_c_at_the_prompt_shows_the_cursor_and_ends_by_the_signal() -> anyhow::Result<()> {
    let fixture = SessionFixture::new()?;
    let mut command = fixture.database.command();
    command
        .args(["session", "foo1", "--agent", "claude"])
        .env("PATH", &fixture.child_path)
        .env("NO_COLOR", "1");
    let mut session = expectrl::Session::spawn(command)?;
    session.set_expect_timeout(Some(std::time::Duration::from_secs(10)));
    session.expect("(y/n)")?;
    let raw_input_deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while terminal_reads_lines(&session)? {
        anyhow::ensure!(
            std::time::Instant::now() < raw_input_deadline,
            "the prompt never took raw input"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }

    session.send("\x03")?;

    let output = session.expect(expectrl::Eof)?;
    assert!(
        output
            .as_bytes()
            .windows(6)
            .any(|window| window == b"\x1b[?25h"),
        "the cursor stayed hidden: {:?}",
        String::from_utf8_lossy(output.as_bytes())
    );
    assert!(
        matches!(
            session.get_process().wait()?,
            expectrl::process::unix::WaitStatus::Signaled(
                _,
                expectrl::process::unix::Signal::SIGINT,
                _
            )
        ),
        "Ctrl-C must end the process by the signal, as it does without a prompt"
    );
    assert!(terminal_reads_lines(&session)?);
    Ok(())
}

#[cfg(target_os = "linux")]
fn terminal_reads_lines(
    session: &expectrl::Session<expectrl::process::unix::UnixProcess, impl std::any::Any>,
) -> anyhow::Result<bool> {
    use std::os::fd::AsRawFd as _;

    let terminal = session.get_process().get_raw_handle()?;
    let mut attributes = std::mem::MaybeUninit::<libc::termios>::uninit();
    // SAFETY: `tcgetattr` only writes through the pointer, and only a zero return reads it back.
    let attributes = unsafe {
        anyhow::ensure!(
            libc::tcgetattr(terminal.as_raw_fd(), attributes.as_mut_ptr()) == 0,
            "reading the terminal attributes failed"
        );
        attributes.assume_init()
    };
    Ok(attributes.c_lflag & libc::ICANON != 0)
}

#[test]
fn session_requires_yes_without_a_terminal_and_does_not_dispatch() {
    let fixture = SessionFixture::new().unwrap();
    let task_before = task_json(&fixture.database, &task_id("FOO-0001").unwrap()).unwrap();

    let output = fixture
        .database
        .command()
        .args(["session", "FOO-0001", "--agent", "claude"])
        .env("PATH", &fixture.child_path)
        .output()
        .unwrap();

    assert_failure(
        output,
        &["interactive confirmation requires a terminal", "--yes"],
    )
    .unwrap();
    assert_eq!(
        task_json(&fixture.database, &task_id("FOO-0001").unwrap()).unwrap(),
        task_before
    );
}
