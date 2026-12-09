#![cfg(unix)]
#![allow(clippy::unwrap_used, reason = "test setup and assertions")]

//! Lists, searches, and reads synthetic Claude Code and Codex transcripts in a hermetic server's
//! home through the transcript RPCs.

use std::{
    path::{Path, PathBuf},
    process::Child,
};

use mimux_wire::pb::{
    self, agent_service_client::AgentServiceClient, project_service_client::ProjectServiceClient,
};
use tonic::Code;

use crate::support;

const CLAUDE_SESSION: &str = "5f1d2c3b-aaaa-4000-8000-00000000000a";
const CODEX_SESSION: &str = "5f1d2c3b-bbbb-4000-8000-00000000000b";

fn spawn_hermetic_server(port: u16, workspace: &Path) -> Child {
    support::migrate_data_home(&workspace.join(".run/dev-state/data"));
    support::server_command(workspace, &[])
        .args([
            "--hermetic",
            "--port",
            &port.to_string(),
            "--interface",
            "127.0.0.1",
        ])
        .args(support::WEBTRANSPORT_PORT_EPHEMERAL_ARGS)
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap()
}

fn write(path: PathBuf, content: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

/// A Claude session in `project` and a Codex session elsewhere, in the home's default homes.
fn write_transcripts(home: &Path, project: &Path) {
    let cwd = project.display();
    let claude = [
        format!(
            r#"{{"type":"user","timestamp":"2026-03-01T09:00:00Z","sessionId":"s","cwd":"{cwd}","message":{{"role":"user","content":"Deploy the staging server"}}}}"#
        ),
        format!(
            r#"{{"type":"assistant","timestamp":"2026-03-01T09:02:00Z","sessionId":"s","cwd":"{cwd}","message":{{"id":"msg_1","model":"claude-test","content":[{{"type":"text","text":"Staging is deployed."}}],"usage":{{"input_tokens":12,"output_tokens":4}}}}}}"#
        ),
    ];
    write(
        home.join(format!(".claude/projects/-app/{CLAUDE_SESSION}.jsonl")),
        &(claude.join("\n") + "\n"),
    );
    let codex = [
        format!(
            r#"{{"timestamp":"2026-03-01T08:00:00Z","ordinal":0,"type":"session_meta","payload":{{"id":"{CODEX_SESSION}","cwd":"/elsewhere","source":"cli"}}}}"#
        ),
        r#"{"timestamp":"2026-03-01T08:01:00Z","ordinal":1,"type":"event_msg","payload":{"type":"user_message","message":"Summarise the logs"}}"#.to_owned(),
        r#"{"timestamp":"2026-03-01T08:03:00Z","ordinal":2,"type":"event_msg","payload":{"type":"task_complete","last_agent_message":"Nothing failed."}}"#.to_owned(),
    ];
    write(
        home.join(format!(
            ".codex/sessions/2026/03/01/rollout-2026-03-01T08-00-00-{CODEX_SESSION}.jsonl"
        )),
        &(codex.join("\n") + "\n"),
    );
}

fn listed_ids(response: &pb::ListAgentTranscriptsResponse) -> Vec<&str> {
    response
        .sessions
        .iter()
        .map(|session| session.id.as_str())
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn transcripts_are_listed_searched_and_shown_by_project() {
    let workspace = tempfile::tempdir().unwrap();
    let home = workspace.path().join("home");
    let project = home.join("projects").join("app");
    std::fs::create_dir_all(&project).unwrap();
    write_transcripts(&home, &project);
    let server = support::spawn_on_free_port(|port| spawn_hermetic_server(port, workspace.path()));
    let channel = support::connect(server.port()).await;
    ProjectServiceClient::new(channel.clone())
        .create_project(support::create_project_request(&support::new_project(
            "AP", "App", &project, "app",
        )))
        .await
        .unwrap();
    let mut agents = AgentServiceClient::new(channel);

    let all = agents
        .list_agent_transcripts(pb::ListAgentTranscriptsRequest::default())
        .await
        .unwrap()
        .into_inner();
    assert_eq!(listed_ids(&all), [CLAUDE_SESSION, CODEX_SESSION]);
    let backlog = all.backlog.unwrap();
    assert_eq!((backlog.files_pending, backlog.bytes_pending), (0, 0));
    assert_eq!(all.sessions[1].account, "main");
    assert_eq!(all.sessions[1].harness, i32::from(pb::AgentHarness::Codex));

    let in_project = pb::AgentTranscriptFilter {
        project: Some("AP".to_owned()),
        ..pb::AgentTranscriptFilter::default()
    };
    let app = agents
        .list_agent_transcripts(pb::ListAgentTranscriptsRequest {
            filter: Some(in_project.clone()),
            ..pb::ListAgentTranscriptsRequest::default()
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(listed_ids(&app), [CLAUDE_SESSION]);
    let session = &app.sessions[0];
    assert_eq!(session.project_id.as_deref(), Some("AP"));
    assert_eq!(session.turns, 1);
    assert_eq!(session.tokens.unwrap().output, 4);

    let hits = agents
        .search_agent_transcripts(pb::SearchAgentTranscriptsRequest {
            filter: Some(in_project),
            query: "deploy".to_owned(),
            ..pb::SearchAgentTranscriptsRequest::default()
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(hits.hits.len(), 1);
    assert_eq!(
        hits.hits[0].prompt_snippet.as_deref(),
        Some("«Deploy» the staging server")
    );
    assert_eq!(
        hits.hits[0].answer_snippet.as_deref(),
        Some("Staging is «deployed».")
    );

    let shown = agents
        .get_agent_transcript(pb::GetAgentTranscriptRequest {
            session_id: CODEX_SESSION[..13].to_owned(),
            ..pb::GetAgentTranscriptRequest::default()
        })
        .await
        .unwrap()
        .into_inner();
    assert_eq!(shown.session.unwrap().id, CODEX_SESSION);
    assert_eq!(shown.turns.len(), 1);
    assert_eq!(shown.turns[0].prompt, "Summarise the logs");
    assert_eq!(shown.turns[0].answer.as_deref(), Some("Nothing failed."));

    let ambiguous = agents
        .get_agent_transcript(pb::GetAgentTranscriptRequest {
            session_id: "5f1d2c3b".to_owned(),
            ..pb::GetAgentTranscriptRequest::default()
        })
        .await
        .unwrap_err();
    assert_eq!(ambiguous.code(), Code::InvalidArgument);
    let missing = agents
        .get_agent_transcript(pb::GetAgentTranscriptRequest {
            session_id: "ffff".to_owned(),
            ..pb::GetAgentTranscriptRequest::default()
        })
        .await
        .unwrap_err();
    assert_eq!(missing.code(), Code::NotFound);
    let foreign_token = agents
        .list_agent_transcripts(pb::ListAgentTranscriptsRequest {
            page_token: Some("t1.0.1.2".to_owned()),
            ..pb::ListAgentTranscriptsRequest::default()
        })
        .await
        .unwrap_err();
    assert_eq!(foreign_token.code(), Code::InvalidArgument);
}
