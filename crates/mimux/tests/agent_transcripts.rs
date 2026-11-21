//! `mimux agents transcripts` against an isolated server whose home holds one synthetic Claude Code
//! transcript in a registered project.

use std::fs;

use serde_json::Value;

use crate::support::{Fixture, TestResult};

const SESSION: &str = "7c0ffee0-aaaa-4000-8000-00000000000a";

fn transcript(project: &str) -> String {
    [
        format!(
            r#"{{"type":"user","timestamp":"2026-03-01T09:00:00Z","sessionId":"s","cwd":"{project}","message":{{"role":"user","content":"Water the greenhouse seedlings"}}}}"#
        ),
        format!(
            r#"{{"type":"assistant","timestamp":"2026-03-01T09:04:00Z","sessionId":"s","cwd":"{project}","message":{{"id":"msg_1","model":"claude-test","content":[{{"type":"text","text":"The seedlings are watered."}}],"usage":{{"input_tokens":30,"output_tokens":9}}}}}}"#
        ),
    ]
    .join("\n")
        + "\n"
}

fn stdout(output: &std::process::Output) -> TestResult<String> {
    if !output.status.success() {
        return Err(format!(
            "mimux exited with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        )
        .into());
    }
    Ok(String::from_utf8(output.stdout.clone())?)
}

#[test]
fn transcripts_list_search_and_show_through_the_cli() -> TestResult {
    let fixture = Fixture::new()?;
    let server = fixture.start_server()?;
    let project = fixture.add_project(server.port, "GRN", "Greenhouse")?;
    let path = fixture.path(&format!(
        "home/.claude/projects/-greenhouse/{SESSION}.jsonl"
    ));
    fs::create_dir_all(path.parent().ok_or("no parent")?)?;
    fs::write(&path, transcript(&project.display().to_string()))?;
    let transcripts = |arguments: &[&str]| {
        let mut command = vec!["agents", "transcripts"];
        command.extend_from_slice(arguments);
        fixture
            .mimux(server.port, &command)
            .and_then(|output| stdout(&output))
    };

    let listed: Value =
        serde_json::from_str(&transcripts(&["list", "--project", "GRN", "--json"])?)?;
    let session = &listed["sessions"][0];
    assert_eq!(session["id"], SESSION, "{listed}");
    assert_eq!(session["project_id"], "GRN", "{listed}");
    assert_eq!(session["active_ms"], 240_000, "{listed}");
    assert_eq!(session["tokens"]["total"], 39, "{listed}");
    assert_eq!(
        listed["sessions"].as_array().map(Vec::len),
        Some(1),
        "{listed}"
    );

    let rows = transcripts(&["list", "--harness", "codex"])?;
    assert_eq!(rows, "no sessions match\n");

    let hits = transcripts(&["search", "seedling", "--in", "answers"])?;
    assert!(
        hits.starts_with("7c0ffee0 turn 0  ")
            && hits.contains("  answer  GRN  The «seedlings» are watered."),
        "{hits}"
    );

    let shown = transcripts(&["show", "7c0ffee0", "--chars", "12"])?;
    assert!(
        shown.starts_with(&format!(
            "session {SESSION}  claude/main  project GRN (Greenhouse)\n"
        )),
        "{shown}"
    );
    assert!(shown.contains("  prompt: Water the g…\n"), "{shown}");

    let missing = fixture.mimux(server.port, &["agents", "transcripts", "show", "ffffffff"])?;
    assert_eq!(missing.status.code(), Some(6), "{missing:?}");
    Ok(())
}
