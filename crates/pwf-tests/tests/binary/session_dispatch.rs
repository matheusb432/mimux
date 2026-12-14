#![cfg(unix)]

use std::fs;

use assert_cmd::prelude::OutputAssertExt as _;
use pwf_client::pb;

use crate::support::{SessionFixture, task_id, task_json};

#[test]
fn session_without_task_ids_or_a_terminal_keeps_its_usage_error_before_connecting()
-> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let output = crate::support::command()
        .args(["session", "--agent", "claude"])
        .env("MIMUX_RUNTIME_DIR", root.path())
        .output()?;
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    let stderr = String::from_utf8(output.stderr)?;
    assert!(
        stderr.contains("required arguments were not provided") && stderr.contains("<IDS>"),
        "{stderr}"
    );
    assert!(stderr.contains("Usage: pwf session"), "{stderr}");
    Ok(())
}

#[test]
fn session_snippets_append_in_requested_order_to_one_context() -> anyhow::Result<()> {
    let fixture = SessionFixture::new()?;
    fixture.add_task("second task");
    let config = fixture.database.write_user_config("")?;
    fs::write(
        config.with_file_name("session.toml"),
        "[snippets]\ng = 'grill me.'\nr = 'review first.'\n",
    )?;
    for (flags, expected) in [
        (vec!["--with:g"], "grill me."),
        (vec!["-w:r"], "review first."),
        (vec!["--with:g,r"], "grill me.\n\nreview first."),
        (vec!["--with:r,g"], "review first.\n\ngrill me."),
        (
            vec!["--with:g", "--with:r", "--push-prompt", "extra context"],
            "extra context\n\ngrill me.\n\nreview first.",
        ),
    ] {
        let output = fixture
            .database
            .command()
            .args(["session", "foo1,foo2", "--dry"])
            .args(flags)
            .env("PATH", &fixture.child_path)
            .output()?;
        assert!(output.status.success(), "{output:?}");
        let stdout = String::from_utf8(output.stdout)?;
        assert!(
            stdout.contains(&format!(
                "<pwf_session_context>\n{expected}\n</pwf_session_context>\n\n<pwf_task>"
            )),
            "{stdout}"
        );
        assert_eq!(stdout.matches("<pwf_session_context>").count(), 1);
        assert_eq!(stdout.matches("<pwf_task>").count(), 2);
    }
    Ok(())
}

#[test]
fn invalid_snippet_selections_fail_before_launch_without_changing_the_task() -> anyhow::Result<()> {
    let fixture = SessionFixture::new()?;
    fixture.install_claude()?;
    let before = task_json(&fixture.database, &task_id("FOO-0001")?)?;
    let config = fixture.database.write_user_config("")?;
    fs::write(
        config.with_file_name("session.toml"),
        "[snippets]\ng = 'grill me.'\n",
    )?;
    let log = fixture.directory().join("invalid-snippet.log");
    for (flag, code, message) in [
        ("--with:missing", 1, "unknown session snippet 'missing'"),
        ("--with:g,missing", 1, "unknown session snippet 'missing'"),
        ("--with:g,", 2, "invalid value"),
        ("--with:,g", 2, "invalid value"),
        ("--with:", 2, "invalid value"),
    ] {
        let output = fixture
            .database
            .command()
            .args(["session", "foo1", "--agent", "claude", "--yes", flag])
            .env("PATH", &fixture.child_path)
            .env("CLAUDE_STUB_LOG", &log)
            .output()?;
        assert_eq!(output.status.code(), Some(code), "{output:?}");
        let stderr = String::from_utf8(output.stderr)?;
        assert!(stderr.contains(message), "{stderr}");
        assert!(!log.exists());
    }
    assert_eq!(task_json(&fixture.database, &task_id("FOO-0001")?)?, before);
    Ok(())
}

#[test]
fn session_settings_drive_dry_run_and_launch_with_independent_overrides() -> anyhow::Result<()> {
    let fixture = SessionFixture::new()?;
    fixture.install_claude()?;
    let config = fixture.database.write_user_config("")?;
    fs::write(
        config.with_file_name("session.toml"),
        "agent = 'claude'\nmodel = 'opus'\neffort = 'xhigh'\n",
    )?;
    for (flags, agent, model, effort) in [
        (vec![], "claude", Some("opus"), "xhigh"),
        (vec!["--model", "sonnet"], "claude", Some("sonnet"), "xhigh"),
        (vec!["--model", "default"], "claude", Some("opus"), "xhigh"),
        (vec!["--effort", "low"], "claude", Some("opus"), "low"),
        (vec!["--agent", "codex"], "codex", None, "xhigh"),
    ] {
        let output = fixture
            .database
            .command()
            .args(["session", "foo1", "--dry"])
            .args(flags)
            .env("PATH", &fixture.child_path)
            .output()?;
        assert!(output.status.success(), "{output:?}");
        let stdout = String::from_utf8(output.stdout)?;
        let model_display = model.unwrap_or("agent configuration");
        assert!(
            stdout.contains(&format!(
                "agent: {agent}\nmodel: {model_display}\neffort: {effort}"
            )),
            "{stdout}"
        );
        if let Some(model) = model {
            assert!(stdout.contains(&format!("--model {model}")), "{stdout}");
        } else {
            assert!(!stdout.contains("--model"), "{stdout}");
        }
        assert!(!stdout.contains("default"), "{stdout}");
    }
    let log = fixture.directory().join("configured-claude.log");
    fixture
        .database
        .command()
        .args(["session", "foo1", "--yes"])
        .env("PATH", &fixture.child_path)
        .env("CLAUDE_STUB_LOG", &log)
        .assert()
        .success();
    let launch = fs::read_to_string(log)?;
    assert!(
        launch.contains("arg=--model\0arg=opus\0arg=--effort\0arg=xhigh\0"),
        "{launch:?}"
    );
    Ok(())
}

#[test]
fn agent_accounts_run_their_configured_program() -> anyhow::Result<()> {
    let fixture = SessionFixture::new()?;
    fixture.install_claude_as("claude-alt")?;
    let config = fixture.database.write_user_config("")?;
    fs::write(
        config.with_file_name("session.toml"),
        "agent = 'codex'\n[accounts.claude]\nalt = 'claude-alt'\n",
    )?;
    let output = fixture
        .database
        .command()
        .args(["session", "foo1", "--dry", "--agent", "claude:alt"])
        .env("PATH", &fixture.child_path)
        .output()?;
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8(output.stdout)?;
    assert!(
        stdout.contains("agent: claude\naccount: alt\nmodel: agent configuration\n"),
        "{stdout}"
    );
    assert!(
        stdout.contains("command: printf '%s' '<pwf_task>"),
        "{stdout}"
    );
    assert!(
        stdout.contains("</pwf_task>' | claude-alt --name"),
        "{stdout}"
    );

    let log = fixture.directory().join("account-claude.log");
    fixture
        .database
        .command()
        .args(["session", "foo1", "-a", "claude:alt", "--yes"])
        .env("PATH", &fixture.child_path)
        .env("CLAUDE_STUB_LOG", &log)
        .assert()
        .success();
    let launch = fs::read_to_string(&log)?;
    assert!(launch.contains("arg=--name\0"), "{launch:?}");
    assert!(launch.contains("session="), "{launch:?}");
    fs::remove_file(&log)?;

    for (agent, code, message) in [
        (
            "claude:missing",
            1,
            "unknown claude account 'missing'; configured: alt",
        ),
        ("codex:alt", 1, "configure it under [accounts.codex]"),
        ("gemini", 2, "must be 'claude' or 'codex'"),
        ("claude:", 2, "invalid value"),
    ] {
        let output = fixture
            .database
            .command()
            .args(["session", "foo1", "--agent", agent, "--yes"])
            .env("PATH", &fixture.child_path)
            .env("CLAUDE_STUB_LOG", &log)
            .output()?;
        assert_eq!(output.status.code(), Some(code), "{agent}: {output:?}");
        let stderr = String::from_utf8(output.stderr)?;
        assert!(stderr.contains(message), "{agent}: {stderr}");
        assert!(!log.exists(), "{agent}");
    }
    Ok(())
}

#[test]
fn sessions_leave_unconfigured_models_to_agent_configuration() -> anyhow::Result<()> {
    let fixture = SessionFixture::new()?;
    fixture.install_claude()?;
    for agent in ["claude", "codex"] {
        for flags in [vec![], vec!["--model", "default"]] {
            let launch_log = fixture.directory().join("agent-launch.log");
            let app_server_log = fixture.directory().join("app-server.jsonl");
            fixture
                .database
                .command()
                .args(["session", "foo1", "--agent", agent, "--yes"])
                .args(flags)
                .env("PATH", &fixture.child_path)
                .env("CLAUDE_STUB_LOG", &launch_log)
                .env("CODEX_STUB_RESUME_LOG", &launch_log)
                .env("CODEX_STUB_APP_SERVER_LOG", &app_server_log)
                .assert()
                .success();

            let launch = fs::read_to_string(&launch_log)?;
            assert!(!launch.contains("arg=--model\0"), "{launch:?}");
            if agent != "codex" {
                continue;
            }
            let requests = fs::read_to_string(&app_server_log)?
                .lines()
                .map(serde_json::from_str::<serde_json::Value>)
                .collect::<Result<Vec<_>, _>>()?;
            let start = requests
                .iter()
                .rfind(|request| request["method"] == "thread/start")
                .ok_or_else(|| anyhow::anyhow!("no Codex thread start request"))?;
            assert!(start["params"]["model"].is_null(), "{start}");
        }
    }
    Ok(())
}

#[tokio::test]
async fn a_task_claimed_by_another_agent_warns_and_still_launches() -> anyhow::Result<()> {
    let fixture = SessionFixture::new()?;
    fixture.install_claude()?;
    let claim = fixture.database.claim_task("FOO-0001").await?;
    let log = fixture.directory().join("claimed-claude.log");
    for (flag, launches) in [("--dry", false), ("--yes", true)] {
        let output = fixture
            .database
            .command()
            .args(["session", "foo1", "--agent", "claude", flag])
            .env("PATH", &fixture.child_path)
            .env("CLAUDE_STUB_LOG", &log)
            .output()?;
        assert!(output.status.success(), "{flag}: {output:?}");
        let stderr = String::from_utf8(output.stderr)?;
        assert!(
            stderr.contains("warning: an agent is already running these tasks")
                && stderr.contains("FOO-0001 by"),
            "{flag}: {stderr}"
        );
        assert_eq!(log.exists(), launches, "{flag}");
    }
    drop(claim);
    Ok(())
}

#[test]
fn session_ignores_invalid_timestamps_on_unselected_tasks() {
    let fixture = SessionFixture::new().unwrap();
    let notes = fixture.directory().join("notes/foo");
    let source = fs::read_to_string(notes.join("FOO-0001.md")).unwrap();
    let broken = source
        .replace("FOO-0001", "FOO-0002")
        .replace("created_at: ", "created_at: invalid-");
    fs::write(notes.join("FOO-0002.md"), broken).unwrap();

    fixture
        .database
        .command()
        .args(["session", "foo1", "--dry"])
        .env("PATH", &fixture.child_path)
        .assert()
        .success();
    fixture
        .database
        .command()
        .args(["session", "foo2", "--dry"])
        .env("PATH", &fixture.child_path)
        .assert()
        .failure();
}

#[test]
fn dry_run_starts_no_agent_process_and_leaves_the_task_unchanged() {
    let fixture = SessionFixture::new().unwrap();
    let task_before = task_json(&fixture.database, &task_id("FOO-0001").unwrap()).unwrap();
    let app_server_log_path = fixture.directory().join("codex-app-server.jsonl");
    let resume_log_path = fixture.directory().join("codex-resume.log");

    let assertion = fixture
        .database
        .command()
        .args([
            "session",
            "--id",
            "foo1",
            "--agent",
            "codex",
            "--dry",
            "--effort",
            "max",
            "--push-prompt",
            "dry-run context",
        ])
        .env("PATH", &fixture.child_path)
        .env("CODEX_STUB_APP_SERVER_LOG", &app_server_log_path)
        .env("CODEX_STUB_RESUME_LOG", &resume_log_path)
        .assert()
        .success();

    let stdout = String::from_utf8(assertion.get_output().stdout.clone()).unwrap();
    assert!(stdout.contains("effort: max"), "{stdout}");
    assert!(stdout.contains("<pwf_session_context>"), "{stdout}");
    assert!(stdout.contains("dry-run context"), "{stdout}");
    assert!(stdout.contains("</pwf_session_context>"), "{stdout}");
    assert!(stdout.contains("<pwf_task>"), "{stdout}");
    assert_eq!(
        task_json(&fixture.database, &task_id("FOO-0001").unwrap()).unwrap(),
        task_before
    );
    assert!(!app_server_log_path.exists());
    assert!(!resume_log_path.exists());
}

#[test]
fn a_dispatched_agent_replaces_the_cli_in_the_project_and_keeps_its_exit_code() {
    let fixture = SessionFixture::new().unwrap();
    fixture.install_claude().unwrap();
    let claude_log_path = fixture.directory().join("claude.log");

    let assert = fixture
        .database
        .command()
        .args([
            "session",
            "--id",
            "FOO-0001",
            "--agent",
            "claude",
            "--yes",
            "--model",
            "manual-model",
        ])
        .env("PATH", &fixture.child_path)
        .env("CLAUDE_STUB_EXIT_CODE", "23")
        .env("CLAUDE_STUB_LOG", &claude_log_path)
        .assert()
        .code(23);
    let stderr = String::from_utf8_lossy(&assert.get_output().stderr);
    assert!(stderr.contains("running FOO-0001 inline..."), "{stderr}");

    let project_path = fixture.directory().join("project");
    let log = fs::read(&claude_log_path).unwrap();
    let entries = log
        .split(|byte| *byte == 0)
        .filter(|entry| !entry.is_empty())
        .map(|entry| String::from_utf8(entry.to_vec()).unwrap())
        .collect::<Vec<_>>();
    let working_directory = std::path::Path::new(entries[0].strip_prefix("cwd=").unwrap());
    assert_eq!(
        working_directory.canonicalize().unwrap(),
        project_path.canonicalize().unwrap()
    );
    assert!(
        !entries
            .iter()
            .any(|entry| entry.starts_with("arg=") && entry.contains("pwf_task")),
        "{entries:?}"
    );
    let prompt = entries
        .iter()
        .find_map(|entry| entry.strip_prefix("stdin="))
        .unwrap();
    assert!(prompt.starts_with("<pwf_task>\nfile: "), "{prompt}");
    assert!(prompt.contains("do the thing"), "{prompt}");
    assert!(prompt.ends_with("\n</pwf_task>"), "{prompt}");
}

#[test]
fn the_program_lookup_uses_the_cli_path_with_no_help_from_the_server() -> anyhow::Result<()> {
    let fixture = SessionFixture::new()?;
    let config = fixture.database.write_user_config("")?;
    fs::write(
        config.with_file_name("session.toml"),
        "[accounts.claude]\nalt = 'pwf-test-claude-account'\n",
    )?;
    let dry_run = || {
        fixture
            .database
            .command()
            .args(["session", "foo1", "--dry", "--agent", "claude:alt"])
            .env("PATH", &fixture.child_path)
            .output()
    };

    let missing = dry_run()?;
    assert!(missing.status.success(), "{missing:?}");
    let stderr = String::from_utf8(missing.stderr)?;
    assert!(
        stderr.contains("pwf-test-claude-account not found on PATH"),
        "{stderr}"
    );

    fixture.install_claude_as("pwf-test-claude-account")?;
    let found = dry_run()?;
    assert!(found.status.success(), "{found:?}");
    let stderr = String::from_utf8(found.stderr)?;
    assert!(!stderr.contains("not found on PATH"), "{stderr}");
    Ok(())
}

#[test]
fn a_codex_session_creates_its_thread_on_the_cli_host_and_resumes_it() -> anyhow::Result<()> {
    let fixture = SessionFixture::new()?;
    let app_server_log = fixture.directory().join("codex-app-server.jsonl");
    let resume_log = fixture.directory().join("codex-resume.log");

    fixture
        .database
        .command()
        .args(["session", "foo1", "--agent", "codex", "--yes"])
        .env("PATH", &fixture.child_path)
        .env("CODEX_STUB_APP_SERVER_LOG", &app_server_log)
        .env("CODEX_STUB_RESUME_LOG", &resume_log)
        .env("CODEX_STUB_RESUME_EXIT_CODE", "24")
        .assert()
        .code(24);

    let requests = fs::read_to_string(app_server_log)?;
    assert!(requests.contains("thread/name/set"), "{requests}");
    let queued = requests
        .lines()
        .map(serde_json::from_str::<serde_json::Value>)
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .find(|request| request["method"] == "thread/queue/add")
        .ok_or_else(|| anyhow::anyhow!("the prompt is not queued on the thread: {requests}"))?;
    assert_eq!(queued["params"]["threadId"], "thr-owned-by-this-request");
    let prompt = queued["params"]["input"][0]["text"]
        .as_str()
        .unwrap_or_default();
    assert!(prompt.starts_with("<pwf_task>\nfile: "), "{prompt}");
    assert!(prompt.contains("do the thing"), "{prompt}");
    let resume = fs::read_to_string(resume_log)?;
    assert!(
        resume.ends_with("arg=thr-owned-by-this-request\0"),
        "{resume:?}"
    );
    assert!(!resume.contains("pwf_task"), "{resume:?}");
    #[cfg(target_os = "linux")]
    {
        let association: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(fixture.database.home().join(
                ".local/state/pwf/agent-sessions/codex/thr-owned-by-this-request.json",
            ))?)?;
        let launch = association["launch"].as_str().unwrap_or_default();
        assert!(launch.ends_with(":codex:FOO-0001"), "{association}");
        assert_eq!(
            association["working_directory"],
            serde_json::json!(fixture.directory().join("project"))
        );
    }
    Ok(())
}

#[test]
fn a_codex_without_the_thread_queue_gets_the_prompt_as_an_argument() -> anyhow::Result<()> {
    let fixture = SessionFixture::new()?;
    let resume_log = fixture.directory().join("codex-resume.log");

    let output = fixture
        .database
        .command()
        .args(["session", "foo1", "--agent", "codex", "--yes"])
        .env("PATH", &fixture.child_path)
        .env("CODEX_STUB_QUEUE_ERROR", "unknown method thread/queue/add")
        .env("CODEX_STUB_RESUME_LOG", &resume_log)
        .output()?;

    assert!(output.status.success(), "{output:?}");
    let stderr = String::from_utf8(output.stderr)?;
    assert!(
        stderr.contains("unknown method thread/queue/add"),
        "{stderr}"
    );
    assert!(
        stderr.contains("passing the prompt as an argument"),
        "{stderr}"
    );
    let resume = fs::read_to_string(resume_log)?;
    assert!(
        resume.contains("arg=thr-owned-by-this-request\0arg=--\0arg=<pwf_task>\n"),
        "{resume:?}"
    );
    Ok(())
}

#[test]
fn a_failed_codex_thread_exits_with_its_cause_and_never_resumes() -> anyhow::Result<()> {
    let fixture = SessionFixture::new()?;
    let resume_log = fixture.directory().join("codex-resume.log");

    let output = fixture
        .database
        .command()
        .args(["session", "foo1", "--agent", "codex", "--yes"])
        .env("PATH", &fixture.child_path)
        .env("CODEX_STUB_NAME_ERROR", "name denied by the stub")
        .env("CODEX_STUB_RESUME_LOG", &resume_log)
        .output()?;

    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let stderr = String::from_utf8(output.stderr)?;
    assert!(stderr.contains("Codex was not launched"), "{stderr}");
    assert!(stderr.contains("name denied by the stub"), "{stderr}");
    assert!(!resume_log.exists());
    Ok(())
}

#[test]
fn dispatch_exports_the_session_context_to_the_agent() -> anyhow::Result<()> {
    let fixture = SessionFixture::new()?;
    fixture.install_claude()?;
    let log_path = fixture.directory().join("session-context.log");
    fixture
        .database
        .command()
        .args(["session", "foo1", "--agent", "claude", "--yes"])
        .env("PATH", &fixture.child_path)
        .env("CLAUDE_STUB_LOG", &log_path)
        .assert()
        .success();
    let log = fs::read_to_string(&log_path)?;
    let context = log
        .split('\0')
        .find_map(|entry| entry.strip_prefix("session="))
        .unwrap_or_default();
    let (session_id, rest) = context.split_once(':').unwrap_or_default();
    assert_eq!(rest, "claude:FOO-0001", "{context:?}");
    assert!(
        session_id.len() == 32 && session_id.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "{context:?}"
    );
    Ok(())
}

#[tokio::test]
async fn worktree_sessions_prepare_the_worktree_and_run_setup_on_the_cli_host() -> anyhow::Result<()>
{
    let mut fixture = SessionFixture::new()?;
    fixture.install_claude()?;
    fixture.install_git()?;
    let config = fixture.database.write_user_config("")?;
    fs::write(
        config.with_file_name("session.toml"),
        "[worktree.setup]\nfoo = 'printf ready > setup-ran'\n",
    )?;
    let checkout = fixture.directory().join("project").canonicalize()?;
    fixture.answer_checkout_queries_on_the_server(&checkout)?;
    let worktree = fixture.directory().canonicalize()?.join("project.foo1");

    let dry_run = fixture
        .database
        .command()
        .args(["session", "foo1", "--dry", "-w:w", "--agent", "claude"])
        .env("PATH", &fixture.child_path)
        .output()?;
    assert!(dry_run.status.success(), "{dry_run:?}");
    let stdout = String::from_utf8(dry_run.stdout)?;
    assert!(
        stdout.contains(&format!(
            "project_path: {}\nworktree: {} (branch foo1, new)\nsetup: printf ready > setup-ran\n",
            worktree.display(),
            worktree.display()
        )),
        "{stdout}"
    );
    assert!(
        stdout.contains(&format!(
            "<pwf_session_context>\nWork in the Git worktree {} on branch `foo1`. Its \
             setup command `printf ready > setup-ran` started with the session and runs in the \
             background.\n</pwf_session_context>",
            worktree.display()
        )),
        "{stdout}"
    );
    assert!(!worktree.exists());

    let log_path = fixture.directory().join("worktree-claude.log");
    let client_state = fixture.directory().join("client-state");
    fixture
        .database
        .command()
        .args(["session", "foo1", "--with:w", "--agent", "claude", "--yes"])
        .env("PATH", &fixture.child_path)
        .env("CLAUDE_STUB_LOG", &log_path)
        .env("XDG_STATE_HOME", &client_state)
        .assert()
        .success();
    let log = fs::read_to_string(&log_path)?;
    let cwd = log
        .split('\0')
        .find_map(|entry| entry.strip_prefix("cwd="))
        .unwrap_or_default();
    assert_eq!(std::path::Path::new(cwd).canonicalize()?, worktree);
    let setup = fixture
        .database
        .session_setup("foo1")
        .await?
        .unwrap_or_default();
    assert!(
        matches!(setup.state, Some(pb::session_setup::State::Succeeded(_))),
        "{setup:?}"
    );
    assert_eq!(fs::read_to_string(worktree.join("setup-ran"))?, "ready");
    assert_eq!(
        std::path::Path::new(&setup.log_path),
        client_state.join("pwf/session-setups/foo1.log")
    );
    Ok(())
}

/// Runs the hidden supervisor to completion against a setup recorded on the fixture's server.
async fn supervise_setup(
    fixture: &SessionFixture,
    directory: &std::path::Path,
    command: &str,
    limits: &[&str],
) -> anyhow::Result<(pb::SessionSetup, String)> {
    let log_path = fixture.directory().join("supervised-setup.log");
    let setup_id = fixture
        .database
        .start_session_setup("foo1", &log_path)
        .await?;
    let output = fixture
        .database
        .command()
        .args(["session-setup", "--tasks", "foo1", "--setup-id", &setup_id])
        .arg("--directory")
        .arg(directory)
        .args(["--command", command])
        .arg("--lock")
        .arg(supervised_setup_lock_path(fixture))
        .args(limits)
        .env("PATH", &fixture.child_path)
        .output()?;
    assert!(output.status.success(), "{output:?}");
    let setup = fixture
        .database
        .session_setup("foo1")
        .await?
        .unwrap_or_default();
    Ok((setup, String::from_utf8(output.stderr)?))
}

fn supervised_setup_lock_path(fixture: &SessionFixture) -> std::path::PathBuf {
    fixture.directory().join("supervised-setup.lock")
}

fn failed_without_exit_code(setup: &pb::SessionSetup) -> bool {
    setup.state
        == Some(pb::session_setup::State::Failed(pb::SessionSetupFailed {
            exit_code: None,
        }))
}

/// Waits for an orphan to be gone: its new parent may take a moment to reap it.
async fn wait_for_process_exit(pid_file: &std::path::Path) -> anyhow::Result<bool> {
    let pid = fs::read_to_string(pid_file)?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while std::time::Instant::now() < deadline {
        let alive = std::process::Command::new("kill")
            .args(["-0", pid.trim()])
            .stderr(std::process::Stdio::null())
            .status()?
            .success();
        if !alive {
            return Ok(true);
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    Ok(false)
}

#[tokio::test]
async fn a_failing_setup_command_reports_its_exit_code() -> anyhow::Result<()> {
    let fixture = SessionFixture::new()?;
    let (setup, _) = supervise_setup(&fixture, fixture.directory(), "exit 3", &[]).await?;
    assert_eq!(
        setup.state,
        Some(pb::session_setup::State::Failed(pb::SessionSetupFailed {
            exit_code: Some(3)
        }))
    );
    Ok(())
}

#[tokio::test]
async fn a_setup_command_that_cannot_spawn_reports_a_failure() -> anyhow::Result<()> {
    let fixture = SessionFixture::new()?;
    let missing = fixture.directory().join("missing-directory");
    let (setup, stderr) = supervise_setup(&fixture, &missing, "true", &[]).await?;
    assert!(failed_without_exit_code(&setup), "{setup:?}");
    assert!(stderr.contains("starting the setup command"), "{stderr}");
    Ok(())
}

#[tokio::test]
async fn an_invalid_setup_command_still_reports_a_failure() -> anyhow::Result<()> {
    let fixture = SessionFixture::new()?;
    let (setup, stderr) = supervise_setup(&fixture, fixture.directory(), "  ", &[]).await?;
    assert!(failed_without_exit_code(&setup), "{setup:?}");
    assert!(stderr.contains("invalid setup command"), "{stderr}");
    Ok(())
}

#[tokio::test]
async fn a_supervisor_that_loses_the_setup_lock_reports_a_failure_and_runs_nothing()
-> anyhow::Result<()> {
    let fixture = SessionFixture::new()?;
    let held = fs::File::create(supervised_setup_lock_path(&fixture))?;
    held.try_lock()?;
    let marker = fixture.directory().join("setup-ran");

    let (setup, stderr) = supervise_setup(
        &fixture,
        fixture.directory(),
        &format!("touch {}", marker.display()),
        &[],
    )
    .await?;

    assert!(failed_without_exit_code(&setup), "{setup:?}");
    assert!(stderr.contains("already running"), "{stderr}");
    assert!(!marker.exists());
    Ok(())
}

#[tokio::test]
async fn the_setup_lock_ends_with_the_supervisor_despite_a_background_child() -> anyhow::Result<()>
{
    let fixture = SessionFixture::new()?;

    let (setup, _) = supervise_setup(
        &fixture,
        fixture.directory(),
        "sleep 5 > /dev/null 2>&1 &",
        &[],
    )
    .await?;

    assert!(
        matches!(setup.state, Some(pb::session_setup::State::Succeeded(_))),
        "{setup:?}"
    );
    fs::File::create(supervised_setup_lock_path(&fixture))?.try_lock()?;
    Ok(())
}

#[tokio::test]
async fn a_timed_out_setup_terminates_its_whole_process_group() -> anyhow::Result<()> {
    let fixture = SessionFixture::new()?;
    let directory = fixture.directory();
    let (setup, stderr) = supervise_setup(
        &fixture,
        directory,
        "trap 'touch terminated; exit 0' TERM; sleep 30 > /dev/null 2>&1 & echo $! > grandchild; wait",
        &["--duration-max-ms", "1000"],
    )
    .await?;
    assert!(failed_without_exit_code(&setup), "{setup:?}");
    assert!(stderr.contains("stopped the setup command"), "{stderr}");
    assert!(directory.join("terminated").exists(), "TERM comes first");
    assert!(wait_for_process_exit(&directory.join("grandchild")).await?);
    Ok(())
}

#[tokio::test]
async fn a_setup_ignoring_term_is_killed_after_the_grace_period() -> anyhow::Result<()> {
    let fixture = SessionFixture::new()?;
    let directory = fixture.directory();
    let (setup, _) = supervise_setup(
        &fixture,
        directory,
        "trap '' TERM; sleep 30 > /dev/null 2>&1 & echo $! > grandchild; wait",
        &["--duration-max-ms", "1000", "--termination-grace-ms", "200"],
    )
    .await?;
    assert!(failed_without_exit_code(&setup), "{setup:?}");
    assert!(wait_for_process_exit(&directory.join("grandchild")).await?);
    Ok(())
}

/// Configures `setup` for the fixture's project and returns its session worktree.
fn configure_worktree_setup(
    fixture: &mut SessionFixture,
    setup: &str,
) -> anyhow::Result<std::path::PathBuf> {
    fixture.install_claude()?;
    fixture.install_git()?;
    let config = fixture.database.write_user_config("")?;
    fs::write(
        config.with_file_name("session.toml"),
        format!("[worktree.setup]\nfoo = '''{setup}'''\n"),
    )?;
    let checkout = fixture.directory().join("project").canonicalize()?;
    fixture.answer_checkout_queries_on_the_server(&checkout)?;
    Ok(fixture.directory().canonicalize()?.join("project.foo1"))
}

#[tokio::test]
async fn a_setup_that_cannot_start_still_launches_the_agent_and_reports_a_failure()
-> anyhow::Result<()> {
    let mut fixture = SessionFixture::new()?;
    configure_worktree_setup(&mut fixture, "true")?;
    let client_state = fixture.directory().join("client-state");
    fs::create_dir_all(&client_state)?;
    // The log directory cannot be created under a file.
    fs::write(client_state.join("pwf"), "")?;
    let agent_log = fixture.directory().join("agent.log");

    let output = fixture
        .database
        .command()
        .args(["session", "foo1", "--with:w", "--agent", "claude", "--yes"])
        .env("PATH", &fixture.child_path)
        .env("CLAUDE_STUB_LOG", &agent_log)
        .env("XDG_STATE_HOME", &client_state)
        .output()?;

    assert!(output.status.success(), "{output:?}");
    let stderr = String::from_utf8(output.stderr)?;
    assert!(stderr.contains("did not start"), "{stderr}");
    assert!(agent_log.exists());
    let setup = fixture
        .database
        .session_setup("foo1")
        .await?
        .unwrap_or_default();
    assert!(failed_without_exit_code(&setup), "{setup:?}");
    Ok(())
}

#[tokio::test]
async fn a_running_setup_keeps_its_log_and_stops_a_second_session_from_starting_another()
-> anyhow::Result<()> {
    let mut fixture = SessionFixture::new()?;
    // The bound leaves no process behind when an assertion below fails.
    let worktree = configure_worktree_setup(
        &mut fixture,
        "echo run >> runs; echo logged; i=0; while [ ! -e release ] && [ $i -lt 400 ]; do \
         sleep 0.05; i=$((i + 1)); done",
    )?;
    let client_state = fixture.directory().join("client-state");
    let log = client_state.join("pwf/session-setups/foo1.log");
    let agent_log = fixture.directory().join("agent.log");
    let session = || {
        let mut command = fixture.database.command();
        command
            .args(["session", "foo1", "--with:w", "--agent", "claude", "--yes"])
            .env("PATH", &fixture.child_path)
            .env("CLAUDE_STUB_LOG", &agent_log)
            .env("XDG_STATE_HOME", &client_state);
        command
    };

    session().assert().success();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !fs::read_to_string(&log).is_ok_and(|log| log.contains("logged"))
        && std::time::Instant::now() < deadline
    {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    fs::remove_file(&agent_log)?;

    let second = session().output()?;

    let stderr = String::from_utf8(second.stderr)?;
    assert!(second.status.success(), "{stderr}");
    assert!(stderr.contains("already running"), "{stderr}");
    assert!(agent_log.exists(), "the second agent still launches");
    assert!(fs::read_to_string(&log)?.contains("logged"));

    fs::write(worktree.join("release"), "")?;
    let setup = fixture
        .database
        .session_setup("foo1")
        .await?
        .unwrap_or_default();
    assert!(
        matches!(setup.state, Some(pb::session_setup::State::Succeeded(_))),
        "{setup:?}"
    );
    assert_eq!(fs::read_to_string(worktree.join("runs"))?, "run\n");
    Ok(())
}

#[tokio::test]
async fn a_setup_outliving_a_server_restart_keeps_its_log_and_blocks_a_second_one()
-> anyhow::Result<()> {
    let mut fixture = SessionFixture::new()?;
    // The bound leaves no process behind when an assertion below fails.
    let worktree = configure_worktree_setup(
        &mut fixture,
        "echo run >> runs; echo logged; i=0; while [ ! -e release ] && [ $i -lt 400 ]; do \
         sleep 0.05; i=$((i + 1)); done",
    )?;
    let checkout = fixture.directory().join("project").canonicalize()?;
    let client_state = fixture.directory().join("client-state");
    let log = client_state.join("pwf/session-setups/foo1.log");
    let agent_log = fixture.directory().join("agent.log");
    let session = |fixture: &SessionFixture| {
        let mut command = fixture.database.command();
        command
            .args(["session", "foo1", "--with:w", "--agent", "claude", "--yes"])
            .env("PATH", &fixture.child_path)
            .env("CLAUDE_STUB_LOG", &agent_log)
            .env("XDG_STATE_HOME", &client_state);
        command
    };
    session(&fixture).assert().success();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !fs::read_to_string(&log).is_ok_and(|log| log.contains("logged"))
        && std::time::Instant::now() < deadline
    {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }

    fixture.answer_checkout_queries_on_the_server(&checkout)?;
    let second = session(&fixture).output()?;

    fs::write(worktree.join("release"), "")?;
    let stderr = String::from_utf8(second.stderr)?;
    assert!(second.status.success(), "{stderr}");
    assert!(stderr.contains("already running"), "{stderr}");
    assert!(fs::read_to_string(&log)?.contains("logged"));
    assert_eq!(fs::read_to_string(worktree.join("runs"))?, "run\n");
    assert_eq!(fixture.database.session_setup("foo1").await?, None);
    Ok(())
}

#[test]
fn session_task_id_usage_errors_exit_two_and_the_split_form_plans_one_task() {
    let fixture = SessionFixture::new().unwrap();

    fixture.database.command().arg("session").assert().code(2);
    let space_separated = fixture
        .database
        .command()
        .args(["session", "foo1", "foo2"])
        .assert()
        .code(2);
    let stderr = String::from_utf8_lossy(&space_separated.get_output().stderr);
    assert!(stderr.contains("space-separated task IDs"), "{stderr}");
    assert!(!stderr.contains("foo1-foo2"), "{stderr}");

    let split = fixture
        .database
        .command()
        .args(["session", "foo", "1", "--dry", "--agent", "claude"])
        .env("PATH", &fixture.child_path)
        .output()
        .unwrap();
    assert!(split.status.success(), "{split:?}");
    assert!(String::from_utf8_lossy(&split.stdout).contains("FOO-0001"));
}

/// Plans `-w:w` for the fixture's project and returns the fixture with the planned worktree.
fn worktree_session() -> anyhow::Result<(SessionFixture, std::path::PathBuf)> {
    let mut fixture = SessionFixture::new()?;
    fixture.install_claude()?;
    fixture.install_git()?;
    let checkout = fixture.directory().join("project").canonicalize()?;
    fixture.answer_checkout_queries_on_the_server(&checkout)?;
    let worktree = fixture.directory().canonicalize()?.join("project.foo1");
    Ok((fixture, worktree))
}

fn run_worktree_session(
    fixture: &SessionFixture,
    environment: &[(&str, &std::path::Path)],
) -> anyhow::Result<std::process::Output> {
    let mut command = fixture.database.command();
    command
        .args(["session", "foo1", "-w:w", "--agent", "claude", "--yes"])
        .env("PATH", &fixture.child_path)
        .env("CLAUDE_STUB_LOG", fixture.directory().join("claude.log"));
    for (name, value) in environment {
        command.env(name, value);
    }
    Ok(command.output()?)
}

#[test]
fn a_worktree_that_cannot_be_created_stops_the_session_before_the_agent() -> anyhow::Result<()> {
    let (fixture, worktree) = worktree_session()?;
    let before = task_json(&fixture.database, &task_id("FOO-0001")?)?;

    let output = run_worktree_session(
        &fixture,
        &[("GIT_STUB_ADD_FAILS", std::path::Path::new("1"))],
    )?;

    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("cannot prepare the session worktree"),
        "{stderr}"
    );
    assert!(stderr.contains("stub cannot add a worktree"), "{stderr}");
    assert!(!stderr.contains("inline..."), "{stderr}");
    assert!(!worktree.exists());
    assert!(!fixture.directory().join("claude.log").exists());
    assert_eq!(task_json(&fixture.database, &task_id("FOO-0001")?)?, before);
    Ok(())
}

#[test]
fn an_existing_worktree_of_the_repository_is_reused_without_adding_it() -> anyhow::Result<()> {
    let (fixture, worktree) = worktree_session()?;
    fs::create_dir_all(&worktree)?;
    fs::write(worktree.join("work-in-progress"), "kept")?;

    let output = run_worktree_session(
        &fixture,
        &[
            ("GIT_STUB_ADD_FAILS", std::path::Path::new("1")),
            ("GIT_STUB_BRANCH", std::path::Path::new("other")),
        ],
    )?;

    assert!(output.status.success(), "{output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("is on branch other, not the planned branch foo1"),
        "{stderr}"
    );
    let log = fs::read_to_string(fixture.directory().join("claude.log"))?;
    let cwd = log
        .split('\0')
        .find_map(|entry| entry.strip_prefix("cwd="))
        .unwrap_or_default();
    assert_eq!(std::path::Path::new(cwd).canonicalize()?, worktree);
    assert_eq!(
        fs::read_to_string(worktree.join("work-in-progress"))?,
        "kept"
    );
    Ok(())
}

#[test]
fn an_existing_directory_of_another_repository_stops_the_session() -> anyhow::Result<()> {
    let (fixture, worktree) = worktree_session()?;
    fs::create_dir_all(&worktree)?;

    let output = run_worktree_session(
        &fixture,
        &[("GIT_STUB_FOREIGN_DIRECTORY", worktree.as_path())],
    )?;

    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("is not a worktree of"), "{stderr}");
    assert!(!fixture.directory().join("claude.log").exists());
    Ok(())
}

#[tokio::test]
async fn a_nested_source_missing_from_its_worktree_stops_before_setup_and_the_agent()
-> anyhow::Result<()> {
    let mut fixture = SessionFixture::new()?;
    fixture.install_claude()?;
    fixture.install_git()?;
    let checkout = fixture.directory().join("mono");
    let source = checkout.join("packages/untracked");
    let notes = fixture.directory().join("notes/bar");
    fs::create_dir_all(&source)?;
    fs::create_dir_all(&notes)?;
    fs::write(notes.join("bar.md"), "---\nid: bar\ntitle: bar\n---\n")?;
    fixture.database.add_directory_project(
        &crate::support::project_id("BAR")?,
        "bar",
        &source,
        &notes,
    );
    fixture
        .database
        .command()
        .args(["task", "add", "bar", "do the thing / do the thing"])
        .assert()
        .success();
    let setup_marker = fixture.directory().join("setup-ran");
    fs::write(
        fixture
            .database
            .write_user_config("")?
            .with_file_name("session.toml"),
        format!(
            "[worktree.setup]\nBAR = 'touch {}'\n",
            setup_marker.display()
        ),
    )?;
    fixture.answer_checkout_queries_on_the_server(&checkout.canonicalize()?)?;
    let agent_log = fixture.directory().join("agent.log");

    let output = fixture
        .database
        .command()
        .args(["session", "bar1", "-w:w", "--agent", "claude", "--yes"])
        .env("PATH", &fixture.child_path)
        .env("CLAUDE_STUB_LOG", &agent_log)
        .output()?;

    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("bar1/packages/untracked does not exist on this host"),
        "{stderr}"
    );
    assert!(stderr.contains("absent at the checkout's HEAD"), "{stderr}");
    assert!(!agent_log.exists());
    assert_eq!(fixture.database.session_setup("bar1").await?, None);
    assert!(!setup_marker.exists());
    Ok(())
}

#[tokio::test]
async fn a_missing_agent_program_starts_no_setup_and_its_exec_error_names_it() -> anyhow::Result<()>
{
    let mut fixture = SessionFixture::new()?;
    let worktree = configure_worktree_setup(&mut fixture, "touch setup-ran")?;
    let config = fixture.database.write_user_config("")?;
    let settings = config.with_file_name("session.toml");
    fs::write(
        &settings,
        format!(
            "{}[accounts.claude]\nghost = 'pwf-test-missing-agent'\n",
            fs::read_to_string(&settings)?
        ),
    )?;

    let output = fixture
        .database
        .command()
        .args([
            "session",
            "foo1",
            "-w:w",
            "--agent",
            "claude:ghost",
            "--yes",
        ])
        .env("PATH", &fixture.child_path)
        .output()?;

    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("executing the inline agent session with pwf-test-missing-agent"),
        "{stderr}"
    );
    assert_eq!(fixture.database.session_setup("foo1").await?, None);
    assert!(!worktree.join("setup-ran").exists());
    Ok(())
}

#[tokio::test]
async fn a_program_found_only_in_the_callers_relative_path_starts_no_setup() -> anyhow::Result<()> {
    let mut fixture = SessionFixture::new()?;
    let worktree = configure_worktree_setup(&mut fixture, "touch setup-ran")?;
    let caller = fixture.directory().join("caller");
    fs::create_dir_all(caller.join("bin"))?;
    let wrapper = fixture.install_claude_as("pwf-test-caller-agent")?;
    fs::rename(wrapper, caller.join("bin/pwf-test-caller-agent"))?;
    let config = fixture.database.write_user_config("")?;
    let settings = config.with_file_name("session.toml");
    fs::write(
        &settings,
        format!(
            "{}[accounts.claude]\nrelative = 'pwf-test-caller-agent'\n",
            fs::read_to_string(&settings)?
        ),
    )?;
    let output = fixture
        .database
        .command()
        .args([
            "session",
            "foo1",
            "-w:w",
            "--agent",
            "claude:relative",
            "--yes",
        ])
        .current_dir(caller)
        .env("PATH", format!("bin:{}", fixture.child_path))
        .output()?;
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert_eq!(fixture.database.session_setup("foo1").await?, None);
    assert!(!worktree.join("setup-ran").exists());
    Ok(())
}

#[test]
fn an_agent_in_the_launch_directorys_relative_path_is_used_after_changing_directory()
-> anyhow::Result<()> {
    let fixture = SessionFixture::new()?;
    let caller = fixture.directory().join("caller");
    fs::create_dir_all(&caller)?;
    let directory = fixture.directory().join("project/bin");
    fs::create_dir_all(&directory)?;
    let wrapper = fixture.install_claude_as("pwf-test-project-agent")?;
    fs::rename(wrapper, directory.join("pwf-test-project-agent"))?;
    let config = fixture.database.write_user_config("")?;
    fs::write(
        config.with_file_name("session.toml"),
        "[accounts.claude]\nrelative = 'pwf-test-project-agent'\n",
    )?;
    let log = fixture.directory().join("relative-agent.log");
    let output = fixture
        .database
        .command()
        .args(["session", "foo1", "--agent", "claude:relative", "--yes"])
        .current_dir(caller)
        .env("PATH", "bin")
        .env("CLAUDE_STUB_LOG", &log)
        .output()?;
    assert!(output.status.success(), "{output:?}");
    assert!(fs::read_to_string(log)?.starts_with(&format!(
        "cwd={}\0",
        fixture.directory().join("project").display()
    )));
    Ok(())
}

#[test]
fn codex_preparation_and_resume_use_the_same_launch_relative_executable() -> anyhow::Result<()> {
    let fixture = SessionFixture::new()?;
    let caller = fixture.directory().join("caller");
    fs::create_dir_all(&caller)?;
    let directory = fixture.directory().join("project/bin");
    fs::create_dir_all(&directory)?;
    fs::rename(
        fixture.directory().join("bin/codex"),
        directory.join("codex"),
    )?;
    let app_server_log = fixture.directory().join("relative-app-server.log");
    let resume_log = fixture.directory().join("relative-resume.log");
    let output = fixture
        .database
        .command()
        .args(["session", "foo1", "--agent", "codex", "--dry"])
        .current_dir(&caller)
        .env("PATH", "bin")
        .env("CODEX_STUB_APP_SERVER_LOG", &app_server_log)
        .env("CODEX_STUB_RESUME_LOG", &resume_log)
        .output()?;
    assert!(output.status.success(), "{output:?}");
    assert!(!String::from_utf8_lossy(&output.stderr).contains("not found on PATH"));
    assert!(!app_server_log.exists());
    assert!(!resume_log.exists());
    let output = fixture
        .database
        .command()
        .args(["session", "foo1", "--agent", "codex", "--yes"])
        .current_dir(caller)
        .env("PATH", "bin")
        .env("CODEX_STUB_APP_SERVER_LOG", &app_server_log)
        .env("CODEX_STUB_RESUME_LOG", &resume_log)
        .output()?;
    assert!(output.status.success(), "{output:?}");
    assert!(fs::read_to_string(app_server_log)?.contains("thread/name/set"));
    assert!(fs::read_to_string(resume_log)?.starts_with(&format!(
        "cwd={}\0",
        fixture.directory().join("project").display()
    )));
    Ok(())
}

#[test]
fn a_frontend_in_a_nested_sources_worktree_infers_that_project() -> anyhow::Result<()> {
    let fixture = SessionFixture::new()?;
    let source = fixture.directory().join("mono/packages/app");
    let notes = fixture.directory().join("notes/bar");
    let worktree_directory = fixture
        .directory()
        .join("mono.worktrees/bar1/packages/app/src");
    fs::create_dir_all(&source)?;
    fs::create_dir_all(&notes)?;
    fs::create_dir_all(&worktree_directory)?;
    fs::write(notes.join("bar.md"), "---\nid: bar\ntitle: bar\n---\n")?;
    fixture.database.add_directory_project(
        &crate::support::project_id("BAR")?,
        "bar",
        &source,
        &notes,
    );

    let output = fixture
        .database
        .command()
        .args(["group", "list"])
        .current_dir(&worktree_directory)
        .output()?;

    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        "No groups in BAR."
    );
    Ok(())
}
