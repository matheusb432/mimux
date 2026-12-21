//! `mimux agents install` and `uninstall` in a disposable home, whose Claude Code and Codex homes
//! start as a user's own configuration left them.

use std::{
    fs,
    path::{Path, PathBuf},
};

use serde_json::{Value, json};

use crate::support::{Fixture, TestResult, unused_port};

const NO_FILES: Vec<(PathBuf, String)> = Vec::new();
const CODEX_EVENTS: [&str; 10] = [
    "SessionStart",
    "UserPromptSubmit",
    "PreToolUse",
    "PermissionRequest",
    "PostToolUse",
    "SubagentStart",
    "SubagentStop",
    "Stop",
    "Interrupt",
    "SessionEnd",
];

/// Runs `mimux agents` with `arguments` and returns its stdout, failing on a failed run.
fn agents(fixture: &Fixture, arguments: &[&str]) -> TestResult<String> {
    let output = fixture.mimux(unused_port()?, &[&["agents"][..], arguments].concat())?;
    if !output.status.success() {
        return Err(format!("mimux agents {arguments:?} failed: {output:?}").into());
    }
    Ok(String::from_utf8(output.stdout)?)
}

/// Every file under `directory` with its contents, so a run that writes nothing can be told.
fn files(directory: &Path) -> TestResult<Vec<(PathBuf, String)>> {
    let mut found = Vec::new();
    let mut pending = vec![directory.to_owned()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(&directory)? {
            let path = entry?.path();
            if path.is_dir() {
                pending.push(path);
            } else {
                found.push((path.clone(), fs::read_to_string(&path)?));
            }
        }
    }
    found.sort();
    Ok(found)
}

fn read_json(path: &Path) -> TestResult<Value> {
    Ok(serde_json::from_str(&fs::read_to_string(path)?)?)
}

/// The commands the hooks of `event` run.
fn hook_commands(hooks: &Value, event: &str) -> Vec<String> {
    hooks["hooks"][event]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|group| group["hooks"].as_array().into_iter().flatten())
        .filter_map(|hook| hook["command"].as_str().map(str::to_owned))
        .collect()
}

/// A Claude Code and a Codex home where the user's own configuration registered pwf under
/// another name and wired Codex's report hooks through an absolute path, with pwf installed.
fn users_own_configuration(fixture: &Fixture) -> TestResult {
    fixture.install("pwf-mcp", "exit 1\n")?;
    let home = fixture.path("home");
    fs::create_dir_all(home.join(".claude"))?;
    fs::create_dir_all(home.join(".codex"))?;
    fs::write(
        home.join(".claude.json"),
        json!({
            "numStartups": 1,
            "mcpServers": {
                "tasks": {"type": "stdio", "command": "pwf-mcp", "args": [], "env": {}},
                "docs": {"type": "http", "url": "https://example.com/mcp"}
            }
        })
        .to_string(),
    )?;
    let codex_hooks: serde_json::Map<String, Value> = CODEX_EVENTS
        .iter()
        .map(|event| {
            let groups = json!([
                {"hooks": [{"type": "command", "command": "notify"}]},
                {"hooks": [{
                    "type": "command",
                    "command": "\"$HOME/.local/bin/mimux\" agents report --codex 2>/dev/null || true"
                }]}
            ]);
            ((*event).to_owned(), groups)
        })
        .collect();
    fs::write(
        home.join(".codex/hooks.json"),
        json!({"hooks": codex_hooks}).to_string(),
    )?;
    fs::write(home.join(".codex/config.toml"), "model = \"gpt-5\"\n")?;
    Ok(())
}

#[test]
fn installing_registers_what_each_home_lacks_once_beside_the_users_own_entries() -> TestResult {
    let fixture = Fixture::new()?;
    users_own_configuration(&fixture)?;
    let home = fixture.path("home");
    let before = files(&home)?;
    let codex_hooks = fs::read_to_string(home.join(".codex/hooks.json"))?;

    let planned = agents(&fixture, &["install", "--dry-run"])?;
    assert!(
        planned.contains("Would add mimux's SessionStart"),
        "{planned}"
    );
    assert_eq!(files(&home)?, before, "a dry run writes nothing");

    let installed = agents(&fixture, &["install"])?;
    let settings = read_json(&home.join(".claude/settings.json"))?;
    for event in ["SessionStart", "PreToolUse", "MessageDisplay", "SessionEnd"] {
        assert_eq!(
            hook_commands(&settings, event),
            ["mimux agents report"],
            "{event}"
        );
    }
    let state = read_json(&home.join(".claude.json"))?;
    assert_eq!(state["numStartups"], 1);
    let mut servers: Vec<&str> = state["mcpServers"]
        .as_object()
        .ok_or("no mcpServers")?
        .keys()
        .map(String::as_str)
        .collect();
    servers.sort_unstable();
    assert_eq!(servers, ["docs", "mimux", "tasks"], "{installed}");
    assert_eq!(
        fs::read_to_string(home.join(".codex/hooks.json"))?,
        codex_hooks,
        "Codex's hooks report already"
    );
    assert!(
        installed.contains("already reports every hook"),
        "{installed}"
    );
    let config = fs::read_to_string(home.join(".codex/config.toml"))?;
    assert!(config.starts_with("model = \"gpt-5\"\n"), "{config}");
    assert!(
        config.contains("[mcp_servers.mimux]\ncommand = \"mimux\"\nargs = [\"mcp\"]"),
        "{config}"
    );
    assert!(
        config.contains("[mcp_servers.pwf]\ncommand = \"pwf-mcp\""),
        "{config}"
    );

    let installed_files = files(&home)?;
    let again = agents(&fixture, &["install"])?;
    assert_eq!(
        files(&home)?,
        installed_files,
        "installing again changes nothing"
    );
    assert!(!again.contains("Added"), "{again}");
    Ok(())
}

#[test]
fn uninstalling_removes_every_mimux_entry_and_keeps_the_rest() -> TestResult {
    let fixture = Fixture::new()?;
    users_own_configuration(&fixture)?;
    let home = fixture.path("home");
    agents(&fixture, &["install"])?;
    let installed = files(&home)?;

    let planned = agents(&fixture, &["uninstall", "--dry-run"])?;
    assert!(planned.contains("Would remove"), "{planned}");
    assert_eq!(files(&home)?, installed, "a dry run writes nothing");

    agents(&fixture, &["uninstall"])?;
    let settings = read_json(&home.join(".claude/settings.json"))?;
    assert_eq!(settings, json!({"hooks": {}}));
    let state = read_json(&home.join(".claude.json"))?;
    assert_eq!(
        state["mcpServers"],
        json!({"docs": {"type": "http", "url": "https://example.com/mcp"}})
    );
    let codex_hooks = read_json(&home.join(".codex/hooks.json"))?;
    for event in CODEX_EVENTS {
        assert_eq!(hook_commands(&codex_hooks, event), ["notify"], "{event}");
    }
    assert_eq!(
        fs::read_to_string(home.join(".codex/config.toml"))?,
        "model = \"gpt-5\"\n"
    );

    let uninstalled = files(&home)?;
    let again = agents(&fixture, &["uninstall"])?;
    assert_eq!(
        files(&home)?,
        uninstalled,
        "uninstalling again changes nothing"
    );
    assert!(again.contains("has no mimux hooks"), "{again}");
    Ok(())
}

#[test]
fn a_default_home_that_does_not_exist_is_skipped_and_a_named_one_is_created() -> TestResult {
    let fixture = Fixture::new()?;
    let skipped = agents(&fixture, &["install"])?;
    assert!(skipped.contains("Skipped Claude Code"), "{skipped}");
    assert!(skipped.contains("Skipped Codex"), "{skipped}");
    assert_eq!(files(&fixture.path("home"))?, NO_FILES);

    let (claude, codex) = (fixture.path("claude-work"), fixture.path("codex-work"));
    let claude_home = claude.to_str().ok_or("not UTF-8")?;
    let codex_home = codex.to_str().ok_or("not UTF-8")?;
    agents(
        &fixture,
        &[
            "install",
            "--claude-home",
            claude_home,
            "--codex-home",
            codex_home,
        ],
    )?;
    for file in [
        claude.join("settings.json"),
        claude.join(".claude.json"),
        codex.join("hooks.json"),
        codex.join("config.toml"),
    ] {
        assert!(file.is_file(), "{} was not written", file.display());
    }
    assert_eq!(files(&fixture.path("home"))?, NO_FILES);
    Ok(())
}

#[test]
fn a_file_that_cannot_be_edited_fails_the_run_before_any_file_is_written() -> TestResult {
    let fixture = Fixture::new()?;
    let home = fixture.path("home");
    fs::create_dir_all(home.join(".claude"))?;
    fs::create_dir_all(home.join(".codex"))?;
    fs::write(home.join(".codex/config.toml"), "model = ")?;
    let before = files(&home)?;

    let output = fixture.mimux(unused_port()?, &["agents", "install"])?;
    assert!(!output.status.success(), "{output:?}");
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("config.toml"),
        "{output:?}"
    );
    assert_eq!(files(&home)?, before);
    Ok(())
}
