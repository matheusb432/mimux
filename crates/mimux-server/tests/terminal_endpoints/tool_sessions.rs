//! Opens projects' tool tabs in a real tmux server, starting stand-ins for pwf and git-tools.

use std::path::Path;

use mimux_wire::pb::{
    self, project_service_client::ProjectServiceClient, run_terminal_command_request::Target,
};
use tonic::Code;

use super::{
    panes::{PaneFixture, eventually, pane_fixture, run_request, shown_pane},
    support,
};

fn ensure_request(project: &str, tool: pb::TerminalTool) -> pb::EnsureTerminalToolSessionRequest {
    pb::EnsureTerminalToolSessionRequest {
        host: None,
        project_id: project.to_owned(),
        tool: tool.into(),
    }
}

async fn ensure(
    fixture: &PaneFixture,
    tool: pb::TerminalTool,
) -> pb::EnsureTerminalToolSessionResponse {
    fixture
        .terminal
        .clone()
        .ensure_terminal_tool_session(ensure_request("WRK", tool))
        .await
        .unwrap()
        .into_inner()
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

/// Waits until the tab's shown pane runs `command`, or a shell when it is `None`.
async fn wait_for_foreground(fixture: &PaneFixture, session: &str, command: Option<&str>) {
    eventually(|| async {
        let pane = shown_pane(&fixture.terminal, session).await?;
        match command {
            Some(command) => pane.foreground_command == command,
            None => pane.foreground_shell,
        }
        .then_some(())
    })
    .await;
}

fn interrupt(fixture: &PaneFixture, session: &str) {
    let target = format!("={session}:");
    let status = fixture
        .tmux(&["send-keys", "-t", &target, "C-c"])
        .unwrap()
        .status()
        .unwrap();
    assert!(status.success());
}

fn start(response: &pb::EnsureTerminalToolSessionResponse) -> pb::TerminalToolStart {
    pb::TerminalToolStart::try_from(response.start).unwrap()
}

#[tokio::test]
async fn a_tool_tab_starts_its_tool_once_and_again_after_it_exits() {
    let Some(fixture) = pane_fixture().await else {
        return;
    };
    let opened = ensure(&fixture, pb::TerminalTool::Pwf).await;
    assert_eq!(
        (opened.session_name.as_str(), opened.created, start(&opened)),
        ("work-pwf", true, pb::TerminalToolStart::Started)
    );
    assert_eq!(runs(&fixture.work, "pwf", 1).await, ["tui WRK"]);
    wait_for_foreground(&fixture, "work-pwf", Some("pwf")).await;
    let pane = shown_pane(&fixture.terminal, "work-pwf").await.unwrap();
    assert_eq!(pane.current_directory.as_deref(), fixture.work.to_str());

    let reopened = ensure(&fixture, pb::TerminalTool::Pwf).await;
    assert_eq!(
        (
            reopened.session_name.as_str(),
            reopened.created,
            start(&reopened)
        ),
        ("work-pwf", false, pb::TerminalToolStart::Running)
    );

    interrupt(&fixture, "work-pwf");
    wait_for_foreground(&fixture, "work-pwf", None).await;
    let restarted = ensure(&fixture, pb::TerminalTool::Pwf).await;
    assert_eq!(
        (restarted.created, start(&restarted)),
        (false, pb::TerminalToolStart::Started)
    );
    assert_eq!(runs(&fixture.work, "pwf", 2).await, ["tui WRK", "tui WRK"]);

    wait_for_foreground(&fixture, "work-pwf", Some("pwf")).await;
    interrupt(&fixture, "work-pwf");
    wait_for_foreground(&fixture, "work-pwf", None).await;
    fixture
        .terminal
        .clone()
        .run_terminal_command(run_request(
            Target::SessionName("work-pwf".to_owned()),
            "sleep 30",
        ))
        .await
        .unwrap();
    wait_for_foreground(&fixture, "work-pwf", Some("sleep")).await;
    let busy = ensure(&fixture, pb::TerminalTool::Pwf).await;
    assert_eq!(start(&busy), pb::TerminalToolStart::OtherProgramInFront);
    assert_eq!(
        runs(&fixture.work, "pwf", 2).await.len(),
        2,
        "nothing typed"
    );
}

#[tokio::test]
async fn gtl_opens_a_project_it_manages_by_id_and_others_in_their_directory() {
    let Some(fixture) = pane_fixture().await else {
        return;
    };
    let opened = ensure(&fixture, pb::TerminalTool::Gtl).await;
    assert_eq!(
        (opened.session_name.as_str(), start(&opened)),
        ("work-gtl", pb::TerminalToolStart::Started)
    );
    assert_eq!(runs(&fixture.work, "git-tools", 1).await, ["tui"]);

    wait_for_foreground(&fixture, "work-gtl", Some("git-tools")).await;
    interrupt(&fixture, "work-gtl");
    wait_for_foreground(&fixture, "work-gtl", None).await;
    let elsewhere = fixture.work.with_file_name("elsewhere");
    std::fs::create_dir(&elsewhere).unwrap();
    fixture
        .terminal
        .clone()
        .run_terminal_command(run_request(
            Target::SessionName("work-gtl".to_owned()),
            &format!("cd {}", elsewhere.display()),
        ))
        .await
        .unwrap();
    eventually(|| async {
        let pane = shown_pane(&fixture.terminal, "work-gtl").await?;
        (pane.current_directory.as_deref() == elsewhere.to_str()).then_some(())
    })
    .await;
    let reopened = ensure(&fixture, pb::TerminalTool::Gtl).await;
    assert_eq!(start(&reopened), pb::TerminalToolStart::Started);
    assert_eq!(runs(&fixture.work, "git-tools", 2).await, ["tui", "tui"]);
    assert!(!elsewhere.join("git-tools-runs").exists());

    gtl_wire::v1::project_service_client::ProjectServiceClient::new(
        support::connect(fixture.port()).await,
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
    wait_for_foreground(&fixture, "work-gtl", Some("git-tools")).await;
    interrupt(&fixture, "work-gtl");
    wait_for_foreground(&fixture, "work-gtl", None).await;
    ensure(&fixture, pb::TerminalTool::Gtl).await;
    assert_eq!(
        runs(&fixture.work, "git-tools", 3).await,
        ["tui", "tui", "tui --id WRK"]
    );
}

#[tokio::test]
async fn tool_tabs_refuse_unknown_tools_and_projects_and_names_another_project_owns() {
    let Some(fixture) = pane_fixture().await else {
        return;
    };
    let mut terminal = fixture.terminal.clone();
    let refused = terminal
        .ensure_terminal_tool_session(ensure_request("WRK", pb::TerminalTool::Unspecified))
        .await
        .unwrap_err();
    assert_eq!(refused.code(), Code::InvalidArgument, "{refused:?}");
    let refused = terminal
        .ensure_terminal_tool_session(ensure_request("NOP", pb::TerminalTool::Pwf))
        .await
        .unwrap_err();
    assert_eq!(refused.code(), Code::NotFound, "{refused:?}");

    let other = fixture.work.with_file_name("other");
    std::fs::create_dir(&other).unwrap();
    ProjectServiceClient::new(support::connect(fixture.port()).await)
        .create_project(support::create_project_request(&support::new_project(
            "WRP", "WRP", &other, "work-pwf",
        )))
        .await
        .unwrap();
    let refused = terminal
        .ensure_terminal_tool_session(ensure_request("WRK", pb::TerminalTool::Pwf))
        .await
        .unwrap_err();
    assert_eq!(refused.code(), Code::FailedPrecondition, "{refused:?}");
    assert!(!fixture.work.join("pwf-runs").exists());
}
