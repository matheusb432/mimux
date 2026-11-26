//! `mimux ask context`, the Ask conversations' `UserPromptSubmit` hook: it hands Claude Code the
//! context pointer once per change and once per conversation, and exits successfully whatever the
//! pointer holds.

use std::{
    fs,
    io::Write as _,
    path::Path,
    process::{Output, Stdio},
};

use serde_json::{Value, json};

use crate::support::{CliFixture, TestResult};

/// Runs the hook with `pointer` as its context file and, when `conversation` names one, the hook
/// input Claude Code writes for a prompt of that conversation on standard input.
fn context(
    fixture: &CliFixture,
    pointer: Option<&Path>,
    conversation: Option<&str>,
) -> TestResult<Output> {
    let hook = conversation.map(|conversation| {
        json!({
            "session_id": conversation,
            "hook_event_name": "UserPromptSubmit",
            "prompt": "what is this session doing?",
        })
    });
    run_context(fixture, pointer, hook.as_ref())
}

fn run_context(
    fixture: &CliFixture,
    pointer: Option<&Path>,
    hook: Option<&Value>,
) -> TestResult<Output> {
    let mut command = fixture.command()?;
    command.args(["ask", "context"]);
    match pointer {
        Some(pointer) => command.env("MIMUX_ASK_CONTEXT_FILE", pointer),
        None => command.env_remove("MIMUX_ASK_CONTEXT_FILE"),
    };
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut input = child.stdin.take().ok_or("the hook has no stdin")?;
    if let Some(hook) = hook {
        input.write_all(hook.to_string().as_bytes())?;
    }
    drop(input);
    Ok(child.wait_with_output()?)
}

/// The hook's `additionalContext`, after checking it ran successfully and printed the hook's JSON.
fn handed(output: &Output) -> TestResult<String> {
    assert!(output.status.success(), "{output:?}");
    let printed: Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(
        printed["hookSpecificOutput"]["hookEventName"],
        "UserPromptSubmit"
    );
    Ok(printed["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .ok_or("the hook output carries no additionalContext")?
        .to_owned())
}

fn assert_silent(output: &Output) {
    assert!(output.status.success(), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
}

#[test]
fn context_is_silent_without_a_pointer() -> TestResult {
    let fixture = CliFixture::new()?;
    let directory = tempfile::tempdir()?;

    let unset = context(&fixture, None, Some("c-1"))?;
    assert_silent(&unset);
    assert!(unset.stderr.is_empty(), "{unset:?}");
    let missing = context(
        &fixture,
        Some(&directory.path().join("ask-mimux.json")),
        Some("c-1"),
    )?;
    assert_silent(&missing);
    assert!(missing.stderr.is_empty(), "{missing:?}");
    Ok(())
}

#[test]
fn context_is_handed_once_per_pointer_change() -> TestResult {
    let fixture = CliFixture::new()?;
    let directory = tempfile::tempdir()?;
    let pointer = directory.path().join("ask-mimux.json");
    fs::write(
        &pointer,
        json!({
            "project": {"id": "MUX", "name": "Mimux", "path": "/src/mimux"},
            "viewed_session": "mimux-2",
        })
        .to_string(),
    )?;

    assert_eq!(
        handed(&context(&fixture, Some(&pointer), Some("c-1"))?)?,
        "The project in view is Mimux (MUX) at /src/mimux. The user summoned you while viewing \
         session mimux-2 on this machine."
    );
    assert_silent(&context(&fixture, Some(&pointer), Some("c-1"))?);

    fs::write(
        &pointer,
        json!({"host": "gus", "viewed_session": "notes"}).to_string(),
    )?;
    assert_eq!(
        handed(&context(&fixture, Some(&pointer), Some("c-1"))?)?,
        "No project is in view. The user summoned you while viewing session notes on host gus."
    );
    assert_silent(&context(&fixture, Some(&pointer), Some("c-1"))?);

    fs::write(&pointer, "{\"viewed_session\": \"not a session\"}")?;
    let invalid = context(&fixture, Some(&pointer), Some("c-1"))?;
    assert_silent(&invalid);
    assert!(
        String::from_utf8(invalid.stderr)?.starts_with("mimux ask context: "),
        "the invalid pointer went unreported"
    );
    Ok(())
}

#[test]
fn an_unchanged_context_is_handed_to_each_new_conversation() -> TestResult {
    let fixture = CliFixture::new()?;
    let directory = tempfile::tempdir()?;
    let pointer = directory.path().join("ask.json");
    fs::write(&pointer, json!({"viewed_session": "notes"}).to_string())?;

    handed(&context(&fixture, Some(&pointer), Some("c-1"))?)?;
    assert_silent(&context(&fixture, Some(&pointer), Some("c-1"))?);
    handed(&context(&fixture, Some(&pointer), Some("c-2"))?)?;
    assert_silent(&context(&fixture, Some(&pointer), Some("c-2"))?);

    // Without the hook input, the conversation is unknown, so every prompt gets the context.
    handed(&context(&fixture, Some(&pointer), None)?)?;
    handed(&context(&fixture, Some(&pointer), None)?)?;
    assert_silent(&context(&fixture, Some(&pointer), Some("c-2"))?);
    Ok(())
}

#[test]
fn a_pointer_at_its_size_limit_is_handed_once() -> TestResult {
    let fixture = CliFixture::new()?;
    let directory = tempfile::tempdir()?;
    let pointer = directory.path().join("ask.json");
    let mut contents = json!({"viewed_session": "notes"}).to_string();
    contents.push_str(
        &" ".repeat(
            usize::try_from(mimux_wire::ask::ASK_CONTEXT_POINTER_BYTES_MAX)? - contents.len(),
        ),
    );
    fs::write(&pointer, contents)?;

    handed(&context(&fixture, Some(&pointer), Some("c-1"))?)?;
    let repeated = context(&fixture, Some(&pointer), Some("c-1"))?;
    assert_silent(&repeated);
    assert!(repeated.stderr.is_empty(), "{repeated:?}");
    Ok(())
}

#[test]
fn code_output_delivered_through_the_hook_is_handed_no_context() -> TestResult {
    let fixture = CliFixture::new()?;
    let directory = tempfile::tempdir()?;
    let pointer = directory.path().join("ask.json");
    fs::write(&pointer, json!({"viewed_session": "notes"}).to_string())?;
    let code_output = json!({
        "session_id": "c-1",
        "hook_event_name": "UserPromptSubmit",
        "source": "poll_event",
        "prompt": "build finished",
    });

    assert_silent(&run_context(&fixture, Some(&pointer), Some(&code_output))?);
    handed(&context(&fixture, Some(&pointer), Some("c-1"))?)?;
    Ok(())
}
