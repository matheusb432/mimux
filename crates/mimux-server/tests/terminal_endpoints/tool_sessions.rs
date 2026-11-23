//! Starts sessions' pwf and gtl companions on a real herdr-core, with stand-ins for pwf and
//! git-tools, and shows them in their session's stream.

use std::path::{Path, PathBuf};

use mimux_models::{terminal::SessionCompanion, terminal_activity::TerminalTool};
use mimux_wire::{
    pb::{
        self, DeleteTerminalSessionRequest, StartScratchTerminalSessionRequest,
        project_service_client::ProjectServiceClient,
        terminal_session_service_client::TerminalSessionServiceClient,
    },
    terminal::{AttachedTerminal, TerminalClientFrame},
};
use tonic::Code;

use super::{
    herdr_core::{HerdrCoreFixture, attached_until, output_until},
    open_named_terminal,
    panes::{eventually, find_on_path, pane_fixture, shown_pane},
    send_client_frame, send_terminal_input, support,
};

type TerminalClient = TerminalSessionServiceClient<support::Channel>;

/// A server on herdr-core running the session `work` of project WRK, whose directory is `work`.
struct CompanionFixture {
    terminal: TerminalClient,
    work: PathBuf,
    server: support::ServerProcess,
    _fixture: HerdrCoreFixture,
}

async fn companion_fixture() -> Option<CompanionFixture> {
    let (Some(bash), Some(sleep)) = (find_on_path("bash"), find_on_path("sleep")) else {
        eprintln!("skipping tool companions: bash or sleep is not installed");
        return None;
    };
    let fixture = HerdrCoreFixture::new()?;
    for tool in ["pwf", "git-tools"] {
        fixture.install_tool(tool, &tool_stand_in(tool, &bash, &sleep));
    }
    let server = support::spawn_on_free_port(|port| fixture.spawn_server(port));
    let channel = support::connect(server.port()).await;
    let mut terminal = TerminalSessionServiceClient::new(channel.clone());
    // Started before the project claims its name.
    terminal
        .start_scratch_terminal_session(StartScratchTerminalSessionRequest {
            name_base: "work".to_owned(),
            host: None,
            directory: None,
        })
        .await
        .unwrap();
    let work = fixture.cwd.path().join("WRK");
    std::fs::create_dir(&work).unwrap();
    ProjectServiceClient::new(channel)
        .create_project(support::create_project_request(&support::new_project(
            "WRK", "WRK", &work, "work",
        )))
        .await
        .unwrap();
    Some(CompanionFixture {
        terminal,
        work,
        server,
        _fixture: fixture,
    })
}

/// A stand-in for `name` that records its arguments in its directory's `<name>-runs`, then runs
/// as a process named `name`, as herdr-core names a terminal's foreground program, until
/// interrupted.
fn tool_stand_in(name: &str, bash: &Path, sleep: &Path) -> String {
    format!(
        "#!{}\nprintf '%s\\n' \"$*\" >> \"$PWD/{name}-runs\"\nwhile :; do '{}' 1; done\n",
        bash.display(),
        sleep.display()
    )
}

fn ensure_request(session: &str, tool: pb::TerminalTool) -> pb::EnsureTerminalToolSessionRequest {
    pb::EnsureTerminalToolSessionRequest {
        host: None,
        session_name: session.to_owned(),
        tool: tool.into(),
    }
}

async fn ensure(
    terminal: &TerminalClient,
    tool: pb::TerminalTool,
) -> (String, bool, pb::TerminalToolStart) {
    let response = terminal
        .clone()
        .ensure_terminal_tool_session(ensure_request("work", tool))
        .await
        .unwrap()
        .into_inner();
    (
        response.session_name,
        response.created,
        pb::TerminalToolStart::try_from(response.start).unwrap(),
    )
}

/// The arguments each run of the stand-in `tool` received in `directory`, once `count` ran.
async fn runs(directory: &Path, tool: &str, count: usize) -> Vec<String> {
    let path = directory.join(format!("{tool}-runs"));
    eventually(|| async {
        let runs: Vec<String> = std::fs::read_to_string(&path)
            .ok()?
            .lines()
            .map(str::to_owned)
            .collect();
        (runs.len() == count).then_some(runs)
    })
    .await
}

async fn wait_for_foreground(terminal: &TerminalClient, session: &str, command: &str) {
    eventually(|| async {
        (shown_pane(terminal, session).await?.foreground_command == command).then_some(())
    })
    .await;
}

const PWF: AttachedTerminal =
    AttachedTerminal::Companion(SessionCompanion::Tool(TerminalTool::Pwf));

#[tokio::test]
async fn a_sessions_pwf_companion_shows_in_its_stream_until_pwf_quits() {
    let Some(fixture) = companion_fixture().await else {
        return;
    };
    let terminal = &fixture.terminal;
    assert_eq!(
        ensure(terminal, pb::TerminalTool::Pwf).await,
        ("pwf-work".to_owned(), true, pb::TerminalToolStart::Started)
    );
    assert_eq!(runs(&fixture.work, "pwf", 1).await, ["tui WRK"]);
    wait_for_foreground(terminal, "pwf-work", "pwf").await;
    let pane = shown_pane(terminal, "pwf-work").await.unwrap();
    assert_eq!(pane.current_directory.as_deref(), fixture.work.to_str());
    assert_eq!(
        ensure(terminal, pb::TerminalTool::Pwf).await,
        ("pwf-work".to_owned(), false, pb::TerminalToolStart::Running)
    );

    let mut ws = open_named_terminal(fixture.server.port(), "work").await;
    send_terminal_input(&mut ws, b"echo session-$((6 * 7))\r".to_vec()).await;
    output_until(&mut ws, "session-42").await;
    send_client_frame(&mut ws, &TerminalClientFrame::Show(PWF)).await;
    attached_until(&mut ws, PWF).await;

    // Quitting pwf ends its companion, which typed it with `exec`, and the session shows again.
    send_terminal_input(&mut ws, b"\x03".to_vec()).await;
    attached_until(&mut ws, AttachedTerminal::Session).await;
    assert_eq!(
        ensure(terminal, pb::TerminalTool::Pwf).await,
        ("pwf-work".to_owned(), true, pb::TerminalToolStart::Started)
    );
    assert_eq!(runs(&fixture.work, "pwf", 2).await, ["tui WRK", "tui WRK"]);

    send_client_frame(&mut ws, &TerminalClientFrame::Show(PWF)).await;
    attached_until(&mut ws, PWF).await;
    send_client_frame(
        &mut ws,
        &TerminalClientFrame::Show(AttachedTerminal::Session),
    )
    .await;
    attached_until(&mut ws, AttachedTerminal::Session).await;
    wait_for_foreground(terminal, "pwf-work", "pwf").await;
}

#[tokio::test]
async fn a_show_frame_for_a_companion_that_does_not_run_leaves_the_session_shown() {
    let Some(fixture) = companion_fixture().await else {
        return;
    };
    let mut ws = open_named_terminal(fixture.server.port(), "work").await;
    send_client_frame(&mut ws, &TerminalClientFrame::Show(PWF)).await;
    send_terminal_input(&mut ws, b"echo still-$((6 * 7))\r".to_vec()).await;
    let shown = output_until(&mut ws, "still-42").await;
    assert!(!shown.contains("\x1b[3J"), "the stream flipped: {shown:?}");
}

#[tokio::test]
async fn gtl_opens_a_project_it_manages_by_id_and_others_in_their_directory() {
    let Some(fixture) = companion_fixture().await else {
        return;
    };
    let terminal = &fixture.terminal;
    assert_eq!(
        ensure(terminal, pb::TerminalTool::Gtl).await,
        ("gtl-work".to_owned(), true, pb::TerminalToolStart::Started)
    );
    assert_eq!(runs(&fixture.work, "git-tools", 1).await, ["tui"]);
    wait_for_foreground(terminal, "gtl-work", "git-tools").await;

    gtl_wire::v1::project_service_client::ProjectServiceClient::new(
        support::connect(fixture.server.port()).await,
    )
    .create_project(gtl_wire::v1::CreateProjectRequest {
        project_id: "WRK".into(),
        project: Some(gtl_wire::v1::ProjectCreation {
            title: "WRK".into(),
            source: Some(gtl_wire::v1::ProjectSource {
                source: Some(gtl_wire::v1::project_source::Source::Directory(
                    gtl_wire::v1::DirectorySource {
                        path: fixture.work.display().to_string(),
                    },
                )),
            }),
            git_remote: None,
            color: None,
            groups: Vec::new(),
            include_in_full_export: None,
        }),
    })
    .await
    .unwrap();
    terminal
        .clone()
        .delete_terminal_session(DeleteTerminalSessionRequest {
            session_name: "gtl-work".to_owned(),
            ..DeleteTerminalSessionRequest::default()
        })
        .await
        .unwrap();
    ensure(terminal, pb::TerminalTool::Gtl).await;
    assert_eq!(
        runs(&fixture.work, "git-tools", 2).await,
        ["tui", "tui --id WRK"]
    );
}

#[tokio::test]
async fn tool_companions_refuse_unknown_tools_sessions_outside_projects_and_companions() {
    let Some(fixture) = companion_fixture().await else {
        return;
    };
    let mut terminal = fixture.terminal.clone();
    for (session, tool, code) in [
        ("work", pb::TerminalTool::Unspecified, Code::InvalidArgument),
        ("loose", pb::TerminalTool::Pwf, Code::NotFound),
        ("pwf-work", pb::TerminalTool::Gtl, Code::FailedPrecondition),
    ] {
        let refused = terminal
            .ensure_terminal_tool_session(ensure_request(session, tool))
            .await
            .unwrap_err();
        assert_eq!(refused.code(), code, "{session}: {refused:?}");
    }
    assert!(!fixture.work.join("pwf-runs").exists());
}

#[tokio::test]
async fn tool_companions_need_herdr_core() {
    let Some(fixture) = pane_fixture().await else {
        return;
    };
    let refused = fixture
        .terminal
        .clone()
        .ensure_terminal_tool_session(ensure_request("work", pb::TerminalTool::Pwf))
        .await
        .unwrap_err();
    assert_eq!(refused.code(), Code::FailedPrecondition, "{refused:?}");
}
