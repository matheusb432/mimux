#![cfg(unix)]

use std::fs;

use serde_json::{Value, json};
use tempfile::TempDir;

use crate::support::{DatabaseFixture, assert_success};

fn session_options(database: &DatabaseFixture, arguments: &[&str]) -> std::process::Output {
    database
        .command()
        .arg("session-options")
        .args(arguments)
        .output()
        .unwrap()
}

#[test]
fn session_options_print_the_configured_choices_and_a_bare_sessions_defaults() -> anyhow::Result<()>
{
    let directory = TempDir::new()?;
    let database = DatabaseFixture::new(directory.path().join("projects.sqlite3"))?;

    let unconfigured = session_options(&database, &["--json"]);
    assert_success(&unconfigured, "list unconfigured session options");
    assert_eq!(
        serde_json::from_slice::<Value>(&unconfigured.stdout)?,
        json!({
            "snippets": [{"id": "w", "text": null}],
            "agents": [
                {"id": "claude", "accounts": []},
                {"id": "codex", "accounts": []},
            ],
            "efforts": ["low", "medium", "high", "xhigh", "max"],
            "defaults": {
                "agent": "codex",
                "account": null,
                "model": null,
                "effort": "high",
                "model_efforts": {},
                "effort_fallback": "high",
            },
        })
    );

    let session = database
        .write_user_config("")?
        .with_file_name("session.toml");
    fs::write(
        &session,
        "agent = 'claude:alt'\nmodel = 'opus'\neffort = 'high'\n\
         [model_efforts]\nopus = 'xhigh'\n\
         [accounts.claude]\nwork = 'claude-work'\nalt = 'claude-alt'\n\
         [snippets]\nsub = 'use subagents.'\ng = 'grill me.'\n",
    )?;
    let configured = session_options(&database, &["--json"]);
    assert_success(&configured, "list configured session options");
    assert_eq!(
        serde_json::from_slice::<Value>(&configured.stdout)?,
        json!({
            "snippets": [
                {"id": "w", "text": null},
                {"id": "g", "text": "grill me."},
                {"id": "sub", "text": "use subagents."},
            ],
            "agents": [
                {"id": "claude", "accounts": ["alt", "work"]},
                {"id": "codex", "accounts": []},
            ],
            "efforts": ["low", "medium", "high", "xhigh", "max"],
            "defaults": {
                "agent": "claude",
                "account": "alt",
                "model": "opus",
                "effort": "xhigh",
                "model_efforts": {"opus": "xhigh"},
                "effort_fallback": "high",
            },
        })
    );
    let text = session_options(&database, &[]);
    assert_success(&text, "show session options");
    let text = String::from_utf8(text.stdout)?;
    assert!(text.contains("Default agent   claude:alt\n"), "{text}");
    assert!(text.contains("g  grill me.\n"), "{text}");

    fs::write(&session, "agent = 'gemini'\n")?;
    let invalid = session_options(&database, &["--json"]);
    assert_eq!(invalid.status.code(), Some(1), "{invalid:?}");
    assert!(invalid.stdout.is_empty(), "{invalid:?}");
    let stderr = String::from_utf8(invalid.stderr)?;
    assert!(stderr.contains("session.toml"), "{stderr}");
    Ok(())
}
