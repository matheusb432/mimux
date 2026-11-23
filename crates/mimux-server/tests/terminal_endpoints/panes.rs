//! Lists, reads, types into, and runs commands in panes of a real tmux server whose socket lives
//! under the test's own `TMUX_TMPDIR`.

use std::{
    os::unix::fs::{MetadataExt as _, PermissionsExt as _},
    path::{Path, PathBuf},
    time::Duration,
};

use mimux_wire::pb::{
    self, project_service_client::ProjectServiceClient, run_terminal_command_request::Target,
    terminal_session_service_client::TerminalSessionServiceClient,
};
use prost::Message as _;
use tonic::Code;

use super::{common, support};

type TerminalClient = TerminalSessionServiceClient<support::Channel>;

/// A server whose tmux runs on the test's own socket, with a project `WRK` in `work` whose
/// sessions are named `work`, and stand-ins for `pwf` and `git-tools` that append their
/// arguments to `pwf-runs` or `git-tools-runs` in their directory and then wait under their
/// own name. Dropping it kills that tmux server through its socket alone.
pub(super) struct PaneFixture {
    pub(super) terminal: TerminalClient,
    pub(super) work: PathBuf,
    cwd: tempfile::TempDir,
    tmux: PathBuf,
    tools: tempfile::TempDir,
    server: Option<support::ServerProcess>,
}

impl PaneFixture {
    pub(super) fn port(&self) -> u16 {
        self.server.as_ref().unwrap().port()
    }

    /// Restarts the server on its port with a configuration of `tables` beside the machine's
    /// name, keeping the tmux server and its sessions.
    async fn restart_configured(&mut self, tables: &str) {
        std::fs::write(
            self.cwd.path().join("xdg-config/mimux/config.toml"),
            support::named_config(tables),
        )
        .unwrap();
        let server = self.server.take().unwrap().restart(|port| {
            common::spawn_server_with_mux(port, self.cwd.path(), "tmux", self.tools.path())
        });
        self.terminal = TerminalSessionServiceClient::new(support::connect(server.port()).await);
        self.server = Some(server);
    }

    /// A command for the fixture's tmux server, reached through its socket alone.
    pub(super) fn tmux(&self, arguments: &[&str]) -> Option<std::process::Command> {
        let user = std::fs::metadata(self.cwd.path()).ok()?.uid();
        let mut command = std::process::Command::new(&self.tmux);
        command
            .arg("-S")
            .arg(
                self.cwd
                    .path()
                    .join("tmux-tmpdir")
                    .join(format!("tmux-{user}"))
                    .join("default"),
            )
            .args(arguments)
            .env_remove("TMUX");
        Some(command)
    }
}

impl Drop for PaneFixture {
    fn drop(&mut self) {
        if let Some(mut kill) = self.tmux(&["kill-server"]) {
            let _ = kill.output();
        }
    }
}

pub(super) fn find_on_path(program: &str) -> Option<PathBuf> {
    std::env::split_paths(&std::env::var_os("PATH")?)
        .map(|directory| directory.join(program))
        .find(|candidate| candidate.is_file())
}

/// A stand-in for the tool `name`: tmux names a pane's foreground after its first argument, so
/// it waits as a `sleep` that bash starts under the tool's name.
fn tool_stand_in(name: &str, bash: &Path, sleep: &Path) -> String {
    format!(
        "#!{}\nprintf '%s\\n' \"$*\" >> \"$PWD/{name}-runs\"\nexec -a {name} '{}' 600\n",
        bash.display(),
        sleep.display()
    )
}

/// Starts the fixture, or returns `None` when tmux, bash, or sleep is not installed.
pub(super) async fn pane_fixture() -> Option<PaneFixture> {
    let (Some(tmux), Some(bash), Some(sleep)) = (
        find_on_path("tmux"),
        find_on_path("bash"),
        find_on_path("sleep"),
    ) else {
        eprintln!("skipping terminal pane endpoints: tmux, bash, or sleep is not installed");
        return None;
    };
    let cwd = tempfile::tempdir().unwrap();
    let tools = tempfile::tempdir().unwrap();
    for (name, contents) in [
        (
            "tmux",
            format!("#!/bin/sh\nexec '{}' -f /dev/null \"$@\"\n", tmux.display()),
        ),
        (
            "systemd-run",
            "#!/bin/sh\nwhile [ \"$1\" != -- ]; do shift; done\nshift\nexec \"$@\"\n".to_owned(),
        ),
        ("pwf", tool_stand_in("pwf", &bash, &sleep)),
        ("git-tools", tool_stand_in("git-tools", &bash, &sleep)),
    ] {
        let path = tools.path().join(name);
        std::fs::write(&path, contents).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let server = support::spawn_on_free_port(|port| {
        common::spawn_server_with_mux(port, cwd.path(), "tmux", tools.path())
    });
    let channel = support::connect(server.port()).await;
    let work = cwd.path().join("WRK");
    std::fs::create_dir(&work).unwrap();
    ProjectServiceClient::new(channel.clone())
        .create_project(support::create_project_request(&support::new_project(
            "WRK", "WRK", &work, "work",
        )))
        .await
        .unwrap();
    Some(PaneFixture {
        terminal: TerminalSessionServiceClient::new(channel),
        work,
        cwd,
        tmux,
        tools,
        server: Some(server),
    })
}

pub(super) async fn eventually<T, F: Future<Output = Option<T>>>(check: impl Fn() -> F) -> T {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(value) = check().await {
            return value;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the session did not reach the expected state in time"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// The pane `session_name` shows, as the server lists it now.
pub(super) async fn shown_pane(
    terminal: &TerminalClient,
    session_name: &str,
) -> Option<pb::TerminalPane> {
    terminal
        .clone()
        .list_terminal_panes(pb::ListTerminalPanesRequest { host: None })
        .await
        .unwrap()
        .into_inner()
        .sessions
        .into_iter()
        .find(|session| session.session_name == session_name)?
        .panes
        .into_iter()
        .find(|pane| pane.active)
}

pub(super) fn run_request(target: Target, command: &str) -> pb::RunTerminalCommandRequest {
    pb::RunTerminalCommandRequest {
        target: Some(target),
        command: command.to_owned(),
        ..pb::RunTerminalCommandRequest::default()
    }
}

fn capture_request(
    session_name: &str,
    line_count: Option<u32>,
) -> pb::CaptureTerminalSessionRequest {
    pb::CaptureTerminalSessionRequest {
        session_name: session_name.to_owned(),
        line_count,
        ..pb::CaptureTerminalSessionRequest::default()
    }
}

fn marker(directory: &Path) -> bool {
    std::fs::read_to_string(directory.join("marker")).is_ok_and(|text| text == "ran")
}

#[tokio::test]
async fn commands_start_new_project_sessions_whose_panes_read_back() {
    let Some(fixture) = pane_fixture().await else {
        return;
    };
    let mut terminal = fixture.terminal.clone();
    let project = || Target::ProjectId("WRK".to_owned());
    let ran = terminal
        .run_terminal_command(run_request(project(), "printf ran > marker"))
        .await
        .unwrap()
        .into_inner();
    assert_eq!((ran.session_name.as_str(), ran.created), ("work", true));
    eventually(|| async { marker(&fixture.work).then_some(()) }).await;

    let elsewhere = fixture.cwd.path().join("elsewhere");
    std::fs::create_dir(&elsewhere).unwrap();
    let ran = terminal
        .run_terminal_command(pb::RunTerminalCommandRequest {
            directory: Some(elsewhere.display().to_string()),
            ..run_request(project(), "printf ran > marker; echo captured-$((6 * 7))")
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!((ran.session_name.as_str(), ran.created), ("work-1", true));
    eventually(|| async { marker(&elsewhere).then_some(()) }).await;
    let captured = eventually(|| {
        let mut terminal = terminal.clone();
        async move {
            let captured = terminal
                .capture_terminal_session(capture_request("work-1", Some(50)))
                .await
                .unwrap()
                .into_inner();
            captured
                .text
                .lines()
                .any(|line| line == "captured-42")
                .then_some(captured)
        }
    })
    .await;
    assert_eq!(captured.pane_id, ran.pane_id);
    assert!(!captured.truncated);

    let pane = shown_pane(&terminal, "work").await.unwrap();
    assert!(pane.foreground_shell, "{pane:?}");
    assert_eq!(pane.current_directory.as_deref(), fixture.work.to_str());
}

/// The `MIMUX_PORT` the shell of a new session of project `WRK` in a new `directory` holds, or
/// `unset`.
async fn new_session_instance_port(fixture: &PaneFixture, directory: &Path) -> String {
    std::fs::create_dir(directory).unwrap();
    let ran = fixture
        .terminal
        .clone()
        .run_terminal_command(pb::RunTerminalCommandRequest {
            directory: Some(directory.display().to_string()),
            ..run_request(
                Target::ProjectId("WRK".to_owned()),
                "printf %s \"${MIMUX_PORT-unset}\" > written && mv written instance-port",
            )
        })
        .await
        .unwrap()
        .into_inner();
    assert!(ran.created, "{ran:?}");
    eventually(|| async { std::fs::read_to_string(directory.join("instance-port")).ok() }).await
}

#[tokio::test]
async fn new_sessions_reach_their_server_unless_clients_reach_it_without_mimux_port() {
    let Some(mut fixture) = pane_fixture().await else {
        return;
    };
    let port = fixture.port();
    let elsewhere = fixture.cwd.path().join("elsewhere");
    assert_eq!(
        new_session_instance_port(&fixture, &elsewhere).await,
        port.to_string()
    );

    fixture
        .restart_configured(&format!("[server]\nport = {port}\n"))
        .await;
    let configured = fixture.cwd.path().join("configured");
    assert_eq!(
        new_session_instance_port(&fixture, &configured).await,
        "unset"
    );
}

#[tokio::test]
async fn scratch_sessions_start_in_the_named_directory_with_or_without_a_command() {
    let Some(fixture) = pane_fixture().await else {
        return;
    };
    let mut terminal = fixture.terminal.clone();
    let [plain, commanded] = ["plain", "commanded"].map(|name| {
        let directory = fixture.cwd.path().join(name);
        std::fs::create_dir(&directory).unwrap();
        directory
    });
    let started = terminal
        .start_scratch_terminal_session(pb::StartScratchTerminalSessionRequest {
            name_base: "shell".to_owned(),
            host: None,
            directory: Some(plain.display().to_string()),
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(started.session_name, "shell");
    let pane = eventually(|| shown_pane(&terminal, "shell")).await;
    assert_eq!(pane.current_directory.as_deref(), plain.to_str());

    let ran = terminal
        .run_terminal_command(pb::RunTerminalCommandRequest {
            directory: Some(commanded.display().to_string()),
            ..run_request(
                Target::ScratchNameBase("shell".to_owned()),
                "printf ran > marker",
            )
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!((ran.session_name.as_str(), ran.created), ("shell-1", true));
    eventually(|| async { marker(&commanded).then_some(()) }).await;
    assert!(!marker(&plain));
}

#[tokio::test]
async fn only_a_session_waiting_at_its_shell_takes_a_command() {
    let Some(fixture) = pane_fixture().await else {
        return;
    };
    let mut terminal = fixture.terminal.clone();
    terminal
        .run_terminal_command(run_request(Target::ProjectId("WRK".to_owned()), "true"))
        .await
        .unwrap();
    let session = || Target::SessionName("work".to_owned());
    let ran = terminal
        .run_terminal_command(run_request(session(), "sleep 30"))
        .await
        .unwrap()
        .into_inner();
    assert!(!ran.created);
    eventually(|| async {
        let pane = shown_pane(&terminal, "work").await?;
        (pane.foreground_command == "sleep" && !pane.foreground_shell).then_some(())
    })
    .await;
    let busy = terminal
        .run_terminal_command(run_request(session(), "printf ran > marker"))
        .await
        .unwrap_err();
    assert_eq!(busy.code(), Code::FailedPrecondition, "{busy:?}");
    let detail = pb::ErrorDetail::decode(busy.details()).unwrap();
    assert_eq!(detail.reason(), pb::ErrorReason::TerminalSessionBusy);
    assert_eq!(detail.session_name.as_deref(), Some("work"));

    let typed = terminal
        .send_terminal_input(pb::SendTerminalInputRequest {
            session_name: "work".to_owned(),
            keys: vec!["C-c".to_owned()],
            ..pb::SendTerminalInputRequest::default()
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(typed.pane_id, ran.pane_id);
    eventually(|| async {
        shown_pane(&terminal, "work")
            .await?
            .foreground_shell
            .then_some(())
    })
    .await;
    terminal
        .run_terminal_command(run_request(session(), "printf ran > marker"))
        .await
        .unwrap();
    eventually(|| async { marker(&fixture.work).then_some(()) }).await;
}

#[tokio::test]
async fn commands_quoted_for_sh_type_only_into_posix_shells() {
    let Some(fixture) = pane_fixture().await else {
        return;
    };
    let mut terminal = fixture.terminal.clone();
    // tmux names a shell by the path it runs from, so `sh` under the name `fish` reads as fish.
    let fish = fixture.cwd.path().join("fish");
    std::os::unix::fs::symlink("/bin/sh", &fish).unwrap();
    let posix = |target, command: &str| pb::RunTerminalCommandRequest {
        posix_shell_required: true,
        ..run_request(target, command)
    };
    let session = || Target::SessionName("work".to_owned());
    let reason = |status: &tonic::Status| {
        pb::ErrorDetail::decode(status.details())
            .ok()
            .and_then(|detail| pb::ErrorReason::try_from(detail.reason).ok())
    };

    terminal
        .run_terminal_command(posix(Target::ProjectId("WRK".to_owned()), "true"))
        .await
        .unwrap();
    terminal
        .run_terminal_command(posix(session(), &format!("exec {}", fish.display())))
        .await
        .unwrap();
    eventually(|| async {
        let pane = shown_pane(&terminal, "work").await?;
        (pane.foreground_command == "fish" && pane.foreground_shell).then_some(())
    })
    .await;
    let refused = terminal
        .run_terminal_command(posix(session(), "printf ran > marker"))
        .await
        .unwrap_err();
    assert_eq!(refused.code(), Code::FailedPrecondition, "{refused:?}");
    assert_eq!(
        reason(&refused),
        Some(pb::ErrorReason::TerminalShellNotPosix)
    );
    assert!(refused.message().contains("fish"), "{refused:?}");

    let set_shell = fixture
        .tmux(&[
            "set-option",
            "-g",
            "default-shell",
            &fish.display().to_string(),
        ])
        .unwrap()
        .output()
        .unwrap();
    assert!(set_shell.status.success(), "{set_shell:?}");
    let refused = terminal
        .run_terminal_command(posix(
            Target::ScratchNameBase("agents".to_owned()),
            "printf ran > marker",
        ))
        .await
        .unwrap_err();
    assert_eq!(
        reason(&refused),
        Some(pb::ErrorReason::TerminalShellNotPosix)
    );
    assert!(shown_pane(&terminal, "agents").await.is_none());
    let ran = terminal
        .run_terminal_command(run_request(
            Target::ScratchNameBase("agents".to_owned()),
            "true",
        ))
        .await
        .unwrap()
        .into_inner();
    assert_eq!((ran.session_name.as_str(), ran.created), ("agents", true));
    assert!(!marker(&fixture.work));
}

#[tokio::test]
async fn pane_requests_refuse_invalid_input_and_missing_targets() {
    let Some(fixture) = pane_fixture().await else {
        return;
    };
    let mut terminal = fixture.terminal.clone();
    let missing = fixture.cwd.path().join("missing").display().to_string();
    let not_found = terminal
        .run_terminal_command(run_request(Target::ProjectId("NOP".to_owned()), "ls"))
        .await
        .unwrap_err();
    let detail = pb::ErrorDetail::decode(not_found.details()).unwrap();
    assert_eq!(
        (detail.reason(), detail.project_id.as_deref()),
        (pb::ErrorReason::ProjectNotFound, Some("NOP"))
    );
    let no_directory = terminal
        .run_terminal_command(pb::RunTerminalCommandRequest {
            directory: Some(missing.clone()),
            ..run_request(Target::ProjectId("WRK".to_owned()), "ls")
        })
        .await
        .unwrap_err();
    let detail = pb::ErrorDetail::decode(no_directory.details()).unwrap();
    assert_eq!(
        (detail.reason(), detail.path.as_deref()),
        (pb::ErrorReason::NotDirectory, Some(missing.as_str()))
    );
    for (request, code) in [
        (
            run_request(Target::SessionName("absent".to_owned()), "ls"),
            Code::NotFound,
        ),
        (
            run_request(Target::ProjectId("NOP".to_owned()), "ls"),
            Code::NotFound,
        ),
        (
            run_request(Target::ProjectId("WRK".to_owned()), "ls\nrm marker"),
            Code::InvalidArgument,
        ),
        (
            pb::RunTerminalCommandRequest {
                directory: Some("relative".to_owned()),
                ..run_request(Target::ProjectId("WRK".to_owned()), "ls")
            },
            Code::InvalidArgument,
        ),
        (
            pb::RunTerminalCommandRequest {
                directory: Some(missing),
                ..run_request(Target::ScratchNameBase("agents".to_owned()), "ls")
            },
            Code::FailedPrecondition,
        ),
        (
            pb::RunTerminalCommandRequest {
                host: Some("unknown".to_owned()),
                ..run_request(Target::SessionName("work".to_owned()), "ls")
            },
            Code::InvalidArgument,
        ),
    ] {
        let error = terminal
            .run_terminal_command(request.clone())
            .await
            .unwrap_err();
        assert_eq!(error.code(), code, "{request:?}: {error:?}");
    }
    let unknown_key = terminal
        .send_terminal_input(pb::SendTerminalInputRequest {
            session_name: "work".to_owned(),
            keys: vec!["Hyper".to_owned()],
            ..pb::SendTerminalInputRequest::default()
        })
        .await
        .unwrap_err();
    assert_eq!(unknown_key.code(), Code::InvalidArgument);
    for (request, code) in [
        (capture_request("work", Some(0)), Code::InvalidArgument),
        (capture_request("absent", None), Code::NotFound),
    ] {
        let error = terminal
            .capture_terminal_session(request.clone())
            .await
            .unwrap_err();
        assert_eq!(error.code(), code, "{request:?}: {error:?}");
    }
}
