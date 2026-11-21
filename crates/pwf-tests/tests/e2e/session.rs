#![cfg(unix)]

use std::fs;

use assert_cmd::prelude::OutputAssertExt as _;

use crate::support::{SessionFixture, task_id, task_json};

#[test]
fn session_dispatches_multiple_tasks_without_persisting_ephemeral_context() {
    let fixture = SessionFixture::new().unwrap();
    fixture.add_task("do the other thing");
    fixture.install_claude().unwrap();
    let claude_log_path = fixture.directory().join("claude.log");
    let first_id = task_id("FOO-0001").unwrap();
    let second_id = task_id("FOO-0002").unwrap();
    let first_before = task_json(&fixture.database, &first_id).unwrap();
    let second_before = task_json(&fixture.database, &second_id).unwrap();

    fixture
        .database
        .command()
        .args([
            "session",
            "--id",
            "foo2,foo1",
            "--agent",
            "claude",
            "--yes",
            "--push-prompt",
            "one more thing in the moment",
        ])
        .env("PATH", &fixture.child_path)
        .env("CLAUDE_STUB_LOG", &claude_log_path)
        .assert()
        .success();

    let dispatch = fs::read_to_string(&claude_log_path).unwrap();
    assert!(
        dispatch.contains("one more thing in the moment"),
        "{dispatch:?}"
    );
    assert_eq!(dispatch.matches("<pwf_task>").count(), 2);
    assert_eq!(
        task_json(&fixture.database, &first_id).unwrap(),
        first_before
    );
    assert_eq!(
        task_json(&fixture.database, &second_id).unwrap(),
        second_before
    );
}

/// The dispatcher `pwf session` opens without task IDs marks tasks with Tab and dispatches them
/// in the order they were marked, as `pwf session IDS -y` would.
#[cfg(target_os = "linux")]
#[test]
fn the_dispatcher_marks_two_tasks_and_dispatches_them_as_one_session() {
    use crate::support::terminal::Terminal;

    let fixture = SessionFixture::new().unwrap();
    fixture.add_task("do the other thing");
    fixture.add_task("do a third thing");
    fixture.install_claude().unwrap();
    let claude_log_path = fixture.directory().join("claude.log");
    let mut command = fixture.database.command();
    command
        .args(["session", "--agent", "claude"])
        .current_dir(fixture.directory().join("project"))
        .env("PATH", &fixture.child_path)
        .env("CLAUDE_STUB_LOG", &claude_log_path);
    let mut terminal = Terminal::spawn(command);
    terminal.expect("3 open tasks");
    terminal.expect("$ pwf session FOO-0003 -a claude -y");
    terminal.send("\t");
    terminal.send("\x1b[B");
    terminal.send("\t");
    terminal.expect("$ pwf session FOO-0003,FOO-0001 -a claude -y");
    terminal.send("\r");

    let dispatch = completed_dispatch(&claude_log_path);
    let session = dispatch
        .split('\0')
        .find_map(|field| field.strip_prefix("session="))
        .unwrap_or_else(|| panic!("{dispatch:?}"));
    assert!(
        session.ends_with(":claude:FOO-0003,FOO-0001"),
        "{session:?}"
    );
    let first = dispatch.find("id: FOO-0003").unwrap();
    let second = dispatch.find("id: FOO-0001").unwrap();
    assert!(first < second, "{dispatch:?}");
    assert!(!dispatch.contains("id: FOO-0002"), "{dispatch:?}");
}

/// The dispatcher's Alt chords choose the agent, a snippet, and the effort, as the GUI task
/// picker's do, and Enter dispatches with them.
#[cfg(target_os = "linux")]
#[test]
fn the_dispatcher_dispatches_with_the_agent_snippet_and_effort_its_keys_choose() {
    use crate::support::terminal::Terminal;

    let fixture = SessionFixture::new().unwrap();
    fixture.install_claude().unwrap();
    let config = fixture.database.write_user_config("").unwrap();
    fs::write(
        config.with_file_name("session.toml"),
        "[snippets]\ng = 'grill me.'\n",
    )
    .unwrap();
    let claude_log_path = fixture.directory().join("claude.log");
    let mut command = fixture.database.command();
    command
        .arg("session")
        .current_dir(fixture.directory().join("project"))
        .env("PATH", &fixture.child_path)
        .env("CLAUDE_STUB_LOG", &claude_log_path);
    let mut terminal = Terminal::spawn(command);
    terminal.expect("$ pwf session FOO-0001 -y");
    terminal.send("\x1ba");
    terminal.send("\x1b2");
    terminal.send("\x1be");
    terminal.expect("$ pwf session FOO-0001 -a claude -w:g -e low -y");
    terminal.send("\r");

    let dispatch = completed_dispatch(&claude_log_path);
    let session = dispatch
        .split('\0')
        .find_map(|field| field.strip_prefix("session="))
        .unwrap_or_else(|| panic!("{dispatch:?}"));
    assert!(session.ends_with(":claude:FOO-0001"), "{session:?}");
    assert!(dispatch.contains("arg=--effort\0arg=low\0"), "{dispatch:?}");
    assert!(dispatch.contains("grill me."), "{dispatch:?}");
}

/// What the Claude stub logged once it finished, or what it had logged after ten seconds.
#[cfg(target_os = "linux")]
fn completed_dispatch(log_path: &std::path::Path) -> String {
    use std::time::{Duration, Instant};

    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let dispatch = fs::read_to_string(log_path).unwrap_or_default();
        if dispatch.ends_with('\0') || Instant::now() > deadline {
            return dispatch;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}
