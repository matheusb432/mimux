#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

//! Drives the session window's task picker through the window shell and the desktop task against
//! a real server whose `pwf` is a stub, as the GTK window forwards keys to it; see [`Fixture`] for
//! the profiles, projects, and sessions. Typed commands land in the stub multiplexer's `calls`.

use std::path::Path;

use mimux_gui::window_shell::{
    WindowShell,
    palette::Notice,
    task_picker::{
        TaskPickerCommand, TaskPickerCommandLine, TaskPickerFetchState, TaskPickerField,
        TaskPickerPreview, TaskPickerRow, TaskPickerTab, TaskPickerView,
    },
};
use support::{
    desktop::{Controller, Fixture, row, selected, shell_panes, shows, tab},
    lines, write_executable,
};

use crate::support;

/// Beta's task, Alpha's, and one of a pwf project no mimux project matches, newest first.
const LISTING: &str = r#"[
  {"id": "ALP-0002", "project": "Alpha", "title": "draw the chart", "status": "active",
   "created": "2026-03-04", "effort": "low", "priority": null, "blocked_by": null,
   "claim": null, "body": "Goals"},
  {"id": "BET-0010", "project": "Beta", "title": "ship the export", "status": "active",
   "created": "2026-03-03", "effort": null, "priority": "high", "blocked_by": [],
   "claim": null, "body": "Plan"},
  {"id": "ZED-0001", "project": "Zed", "title": "elsewhere", "status": "active",
   "created": "2026-03-05", "effort": null, "priority": null, "blocked_by": [],
   "claim": null, "body": ""}
]"#;

const OPTIONS: &str = r#"{
  "snippets": [{"id": "w", "text": null}, {"id": "g", "text": "Use git"}],
  "agents": [{"id": "claude", "accounts": ["alt"]}, {"id": "codex", "accounts": []}],
  "efforts": ["low", "medium", "high", "xhigh", "max"],
  "defaults": {"agent": "claude", "account": null, "model": "opus", "effort": "xhigh",
               "model_efforts": {}, "effort_fallback": "high"}
}"#;

/// The task `pwf task add --json` prints for any shorthand, shaped as `pwf task get --long=json`
/// prints one.
const ADDED: &str = r#"{"id": "BET-0011", "project": "Beta", "title": "tile cache",
  "status": "active", "created": "2026-03-06", "effort": null, "priority": null,
  "blocked_by": [], "claim": null, "body": "- evict by age"}"#;

/// What `pwf task add --dry-run --json` prints for any shorthand.
const DRAFT: &str = r#"{"id": null, "title": "tile cache", "status": "active",
  "body": "- evict by age"}"#;

/// Prints [`LISTING`] or [`OPTIONS`], or for `task add`, [`ADDED`] or with `--dry-run` [`DRAFT`],
/// logging each call's arguments in brackets as one line of `pwf-calls`; fails with the status in
/// `pwf-exit` and the text in `pwf-stderr` while `pwf-exit` exists, and an add alone while
/// `pwf-add-exit` does. Each line goes out in one write, since the picker runs pwf calls at once,
/// such as a fetch's listing beside its options, and their separate writes would interleave.
const PWF: &str = r#"#!/bin/bash
root="$(dirname "$0")"
printf '%s\n' "$(printf '[%s]' "$@")" >> "$root/pwf-calls"
if test -f "$root/pwf-exit"; then cat "$root/pwf-stderr" >&2; exit "$(cat "$root/pwf-exit")"; fi
case "$1 $2" in
  'task add')
    if [[ " $* " == *' --dry-run '* ]]; then cat "$root/pwf-draft"; exit; fi
    if test -f "$root/pwf-add-exit"; then
      cat "$root/pwf-stderr" >&2; exit "$(cat "$root/pwf-add-exit")"
    fi
    cat "$root/pwf-added" ;;
  'task '*) cat "$root/pwf-listing" ;;
  'session-options '*) cat "$root/pwf-options" ;;
  *) exit 64 ;;
esac
"#;

fn stub_pwf_and_panes(directory: &Path) {
    shell_panes(directory);
    write_executable(directory, "pwf", PWF);
    for (name, text) in [
        ("pwf-listing", LISTING),
        ("pwf-options", OPTIONS),
        ("pwf-added", ADDED),
        ("pwf-draft", DRAFT),
    ] {
        std::fs::write(directory.join(name), text).unwrap();
    }
}

/// Makes the stub pwf fail adds with `code`, printing `reason` on stderr, or add again for
/// `None`.
fn fail_pwf_adds(fixture: &Fixture, failure: Option<(i32, &str)>) {
    let directory = fixture.executables.path();
    match failure {
        Some((code, reason)) => {
            std::fs::write(directory.join("pwf-stderr"), reason).unwrap();
            std::fs::write(directory.join("pwf-add-exit"), code.to_string()).unwrap();
        }
        None => std::fs::remove_file(directory.join("pwf-add-exit")).unwrap(),
    }
}

/// The arguments of each `pwf task add` the stub ran, each in brackets, drafts included.
fn pwf_adds(fixture: &Fixture) -> Vec<String> {
    std::fs::read_to_string(fixture.executables.path().join("pwf-calls"))
        .unwrap_or_default()
        .lines()
        .filter(|call| call.starts_with("[task][add]"))
        .map(str::to_owned)
        .collect()
}

/// The request ID an add passed pwf.
fn request_id(add: &str) -> &str {
    add.split("[--request-id=")
        .nth(1)
        .and_then(|rest| rest.split(']').next())
        .unwrap()
}

/// Makes the stub pwf fail with `code`, printing `reason` on stderr.
fn fail_pwf(fixture: &Fixture, code: i32, reason: &str) {
    let directory = fixture.executables.path();
    std::fs::write(directory.join("pwf-stderr"), reason).unwrap();
    std::fs::write(directory.join("pwf-exit"), code.to_string()).unwrap();
}

/// Starts the desktop on `Work`, whose tabs show `beta` before `alpha`, with pwf and the panes
/// stubbed.
async fn start() -> Fixture {
    let mut fixture = Box::pin(Fixture::start_with(stub_pwf_and_panes, "")).await;
    fixture.restored().await;
    fixture
}

fn view(shell: &WindowShell) -> TaskPickerView {
    shell.task_picker_view().unwrap()
}

/// Opens the picker and waits until it read pwf's tasks and options.
async fn open_picker(fixture: &mut Fixture) {
    assert!(fixture.window.shell.open_task_picker());
    fixture
        .window
        .until("read pwf's tasks and options", |shell| {
            shell
                .task_picker_view()
                .is_some_and(|view| view.fetch != TaskPickerFetchState::Loading)
        })
        .await;
    assert_eq!(
        view(&fixture.window.shell).fetch,
        TaskPickerFetchState::Loaded
    );
}

fn command(fixture: &mut Fixture, command: TaskPickerCommand) {
    fixture.window.shell.task_picker_command(command);
}

fn rows(shell: &WindowShell) -> Vec<String> {
    view(shell)
        .rows
        .into_iter()
        .map(|row| match row {
            TaskPickerRow::Task(row) => row.id.text,
            TaskPickerRow::NewTask(row) => format!("+ {}", row.title),
        })
        .collect()
}

fn search(fixture: &mut Fixture, text: &str) {
    command(
        fixture,
        TaskPickerCommand::SetText {
            field: TaskPickerField::Search,
            text: text.to_owned(),
        },
    );
}

fn notice(shell: &WindowShell) -> Option<Notice> {
    shell.task_picker_view().and_then(|view| view.notice)
}

/// How many times the stub multiplexer typed `line` as a command.
fn typed(fixture: &Fixture, line: &str) -> usize {
    fixture
        .tmux_calls()
        .matches(&format!("-l -- {line}\n"))
        .count()
}

#[tokio::test(flavor = "multi_thread")]
async fn enter_types_into_the_idle_shown_session_and_otherwise_shows_a_new_tab_after_it() {
    let mut fixture = start().await;
    let beta = tab(&fixture.window.shell, "beta");
    assert_eq!(selected(&fixture.window.shell), beta);

    open_picker(&mut fixture).await;
    let shell = &fixture.window.shell;
    assert_eq!(
        rows(shell),
        ["BET-0010", "ZED-0001", "ALP-0002"],
        "the shown tab's project leads, then the newest"
    );
    let shown = view(shell);
    assert_eq!(
        shown
            .snippets
            .iter()
            .map(|chip| chip.id.as_str())
            .collect::<Vec<_>>(),
        ["w", "g"]
    );
    assert_eq!(shown.agent.label, "default");
    assert_eq!(
        shown.command_line,
        TaskPickerCommandLine::Ready("pwf session BET-0010 -y".to_owned())
    );

    command(
        &mut fixture,
        TaskPickerCommand::Dispatch(TaskPickerTab::New),
    );
    fixture
        .window
        .until("closed once the command was typed into beta", |shell| {
            !shell.task_picker_shown()
        })
        .await;
    assert_eq!(typed(&fixture, "pwf session BET-0010 -y"), 1);
    assert!(!fixture.tmux_calls().contains("new-session"));
    assert_eq!(row(&fixture.window.shell), ["beta", "alpha"]);
    assert_eq!(selected(&fixture.window.shell), beta);

    fixture.set_busy("beta");
    open_picker(&mut fixture).await;
    command(
        &mut fixture,
        TaskPickerCommand::Dispatch(TaskPickerTab::New),
    );
    fixture
        .window
        .until("showed the new session's tab after beta's", |shell| {
            !shell.task_picker_shown()
                && row(shell) == ["beta", "beta-1", "alpha"]
                && selected(shell) == tab(shell, "beta-1")
                && shows(shell, "beta-1", "ATTACHED beta-1")
        })
        .await;
    assert!(
        fixture
            .tmux_calls()
            .contains("new-session -d -s beta-1 -c "),
        "{}",
        fixture.tmux_calls()
    );
    assert_eq!(typed(&fixture, "pwf session BET-0010 -y"), 2);
    fixture
        .wait_for_saved_tabs(fixture.work, &["beta", "beta-1", "alpha"])
        .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn shift_enter_opens_the_tab_without_showing_it_and_keeps_the_picker() {
    let mut fixture = start().await;
    let beta = tab(&fixture.window.shell, "beta");
    open_picker(&mut fixture).await;
    command(&mut fixture, TaskPickerCommand::ToggleSnippet(1));

    command(
        &mut fixture,
        TaskPickerCommand::Dispatch(TaskPickerTab::NewInBackground),
    );
    fixture
        .window
        .until("opened the new session's tab after beta's", |shell| {
            row(shell) == ["beta", "beta-1", "alpha"]
                && shows(shell, "beta-1", "ATTACHED beta-1")
                && !view(shell).pending
        })
        .await;
    let shell = &fixture.window.shell;
    assert_eq!(selected(shell), beta, "the shown tab stays");
    assert!(shell.task_picker_shown());
    assert_eq!(
        notice(shell),
        Some(Notice::Success("Started BET-0010 in a new tab.".to_owned()))
    );
    assert_eq!(
        view(shell).command_line,
        TaskPickerCommandLine::Ready("pwf session BET-0010 -y -w:g".to_owned()),
        "the options stay"
    );
    assert_eq!(typed(&fixture, "pwf session BET-0010 -y -w:g"), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn ctrl_enter_types_into_the_current_tab_unless_it_is_busy() {
    let mut fixture = start().await;
    open_picker(&mut fixture).await;
    command(
        &mut fixture,
        TaskPickerCommand::Dispatch(TaskPickerTab::Current),
    );
    fixture
        .window
        .until("closed once the command was typed", |shell| {
            !shell.task_picker_shown()
        })
        .await;
    assert_eq!(typed(&fixture, "pwf session BET-0010 -y"), 1);
    assert!(!fixture.tmux_calls().contains("new-session"));
    assert_eq!(row(&fixture.window.shell), ["beta", "alpha"]);

    fixture.set_busy("beta");
    open_picker(&mut fixture).await;
    command(
        &mut fixture,
        TaskPickerCommand::Dispatch(TaskPickerTab::Current),
    );
    fixture
        .window
        .until("refused the busy tab", |shell| {
            matches!(notice(shell), Some(Notice::Failure(_)))
        })
        .await;
    let shell = &fixture.window.shell;
    assert!(shell.task_picker_shown(), "the picker stays");
    assert_eq!(
        notice(shell),
        Some(Notice::Failure(
            "beta is running a program, so BET-0010 did not start; try again once its shell is \
             idle."
                .to_owned()
        ))
    );
    assert_eq!(typed(&fixture, "pwf session BET-0010 -y"), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failing_pwf_says_why_in_the_picker() {
    let mut fixture = start().await;
    fail_pwf(&fixture, 1, "invented settings are invalid");
    assert!(fixture.window.shell.open_task_picker());
    fixture
        .window
        .until("said why pwf failed", |shell| {
            shell
                .task_picker_view()
                .is_some_and(|view| matches!(view.fetch, TaskPickerFetchState::Failed(_)))
        })
        .await;
    let shown = view(&fixture.window.shell);
    assert_eq!(
        shown.fetch,
        TaskPickerFetchState::Failed(
            "pwf's tasks and session options could not be read: pwf failed: invented settings \
             are invalid"
                .to_owned()
        )
    );
    assert_eq!(shown.empty.as_deref(), Some("No tasks to show."));
}

#[tokio::test(flavor = "multi_thread")]
async fn the_last_dispatchs_options_survive_a_relaunch() {
    let mut fixture = start().await;
    open_picker(&mut fixture).await;
    command(&mut fixture, TaskPickerCommand::ToggleSnippet(1));
    command(
        &mut fixture,
        TaskPickerCommand::SetText {
            field: TaskPickerField::Model,
            text: "sonnet".to_owned(),
        },
    );
    command(
        &mut fixture,
        TaskPickerCommand::SetText {
            field: TaskPickerField::Prompt,
            text: "Start with the tests".to_owned(),
        },
    );
    command(
        &mut fixture,
        TaskPickerCommand::Dispatch(TaskPickerTab::Current),
    );
    fixture
        .window
        .until("closed once the command was typed", |shell| {
            !shell.task_picker_shown()
        })
        .await;
    let saved = fixture.port_directory().join("task_picker.json");
    support::wait_for_file(&saved, "sonnet").await;

    fixture.relaunch(Controller::Desktop).await;
    fixture.restored().await;
    open_picker(&mut fixture).await;
    let shown = view(&fixture.window.shell);
    assert_eq!(
        shown.command_line,
        TaskPickerCommandLine::Ready("pwf session BET-0010 -y -w:g -m sonnet".to_owned()),
        "the options start as the last dispatch left them, and the prompt starts empty"
    );
    command(
        &mut fixture,
        TaskPickerCommand::Focus(TaskPickerField::Prompt),
    );
    command(
        &mut fixture,
        TaskPickerCommand::WalkRecents { earlier: true },
    );
    assert_eq!(
        view(&fixture.window.shell).prompt.text,
        "Start with the tests"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn the_new_task_row_drafts_then_adds_its_text_and_starts_the_task_in_a_new_tab() {
    let mut fixture = start().await;
    // A busy shown session leaves Enter a new tab.
    fixture.set_busy("beta");
    open_picker(&mut fixture).await;
    let shorthand = "tile cache / evict by age";
    search(&mut fixture, shorthand);
    fixture
        .window
        .until("showed pwf's draft", |shell| {
            matches!(
                view(shell).preview,
                Some(TaskPickerPreview::NewTask(preview)) if !preview.reading
            )
        })
        .await;
    assert_eq!(rows(&fixture.window.shell), ["+ tile cache"]);
    assert_eq!(
        pwf_adds(&fixture),
        [format!(
            "[task][add][--dry-run][--json][BET][--][{shorthand}]"
        )],
        "one draft of the text as typed"
    );

    command(
        &mut fixture,
        TaskPickerCommand::Dispatch(TaskPickerTab::New),
    );
    fixture
        .window
        .until("showed the new task's session after beta's", |shell| {
            !shell.task_picker_shown()
                && row(shell) == ["beta", "beta-1", "alpha"]
                && selected(shell) == tab(shell, "beta-1")
        })
        .await;
    let adds = pwf_adds(&fixture);
    assert_eq!(adds.len(), 2, "{adds:?}");
    assert!(
        adds[1].starts_with("[task][add][--json][--request-id=mimux-gui-")
            && adds[1].ends_with(&format!("][BET][--][{shorthand}]")),
        "{}",
        adds[1]
    );
    assert_eq!(typed(&fixture, "pwf session BET-0011 -y"), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn alt_enter_adds_without_starting_and_reads_the_tasks_again() {
    let mut fixture = start().await;
    open_picker(&mut fixture).await;
    search(&mut fixture, "tile cache");
    command(&mut fixture, TaskPickerCommand::AddNewTask);
    // The add's answer starts the next reading, so the picker shows its tasks loaded again only
    // once pwf listed them after the add.
    fixture
        .window
        .until("said the task was added and read the tasks", |shell| {
            matches!(notice(shell), Some(Notice::Success(_)))
                && view(shell).fetch == TaskPickerFetchState::Loaded
        })
        .await;
    let shell = &fixture.window.shell;
    assert!(shell.task_picker_shown());
    assert_eq!(view(shell).query, "");
    assert_eq!(
        notice(shell),
        Some(Notice::Success("Added BET-0011.".to_owned()))
    );
    let calls = lines(&fixture.executables.path().join("pwf-calls"));
    let listings = calls
        .iter()
        .filter(|call| call.starts_with("[task][list]"))
        .count();
    assert_eq!(
        listings, 2,
        "the opening's reading, then the one after the add: {calls:#?}"
    );
    assert!(!fixture.tmux_calls().contains("pwf session"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_add_says_why_and_its_retry_adds_the_task_at_most_once() {
    let mut fixture = start().await;
    open_picker(&mut fixture).await;
    search(&mut fixture, "tile cache");
    fail_pwf_adds(&fixture, Some((75, "the server never answered")));
    command(
        &mut fixture,
        TaskPickerCommand::Dispatch(TaskPickerTab::Current),
    );
    fixture
        .window
        .until("said the add failed", |shell| {
            matches!(notice(shell), Some(Notice::Failure(_)))
        })
        .await;
    assert_eq!(
        notice(&fixture.window.shell),
        Some(Notice::Failure(
            "The new task may have been added: pwf cannot reach its server: the server never \
             answered; trying again adds it at most once."
                .to_owned()
        ))
    );

    fail_pwf_adds(&fixture, None);
    command(
        &mut fixture,
        TaskPickerCommand::Dispatch(TaskPickerTab::Current),
    );
    fixture
        .window
        .until("closed once the command was typed", |shell| {
            !shell.task_picker_shown()
        })
        .await;
    let adds: Vec<String> = pwf_adds(&fixture)
        .into_iter()
        .filter(|add| !add.contains("[--dry-run]"))
        .collect();
    assert_eq!(adds.len(), 2, "{adds:?}");
    assert_eq!(request_id(&adds[0]), request_id(&adds[1]));
    assert_eq!(typed(&fixture, "pwf session BET-0011 -y"), 1);

    open_picker(&mut fixture).await;
    search(&mut fixture, "untitled");
    fail_pwf_adds(&fixture, Some((1, "error: shorthand needs a title")));
    command(&mut fixture, TaskPickerCommand::AddNewTask);
    fixture
        .window
        .until("said pwf added nothing", |shell| {
            matches!(notice(shell), Some(Notice::Failure(_)))
        })
        .await;
    assert_eq!(
        notice(&fixture.window.shell),
        Some(Notice::Failure(
            "The new task was not added: pwf failed: error: shorthand needs a title".to_owned()
        ))
    );

    fail_pwf_adds(
        &fixture,
        Some((
            1,
            "error: Added task BET-0011, but reading it back failed: pwf-server did not answer",
        )),
    );
    command(&mut fixture, TaskPickerCommand::AddNewTask);
    fixture
        .window
        .until("said pwf may have added the task", |shell| {
            matches!(notice(shell), Some(Notice::Failure(_)))
        })
        .await;
    assert_eq!(
        notice(&fixture.window.shell),
        Some(Notice::Failure(
            "The new task may have been added: pwf did not print the task it added: error: Added \
             task BET-0011, but reading it back failed: pwf-server did not answer; trying again \
             adds it at most once."
                .to_owned()
        ))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn an_add_that_outlives_its_opening_types_nothing_and_keeps_the_reopened_picker() {
    let mut fixture = start().await;
    open_picker(&mut fixture).await;
    search(&mut fixture, "tile cache");
    command(
        &mut fixture,
        TaskPickerCommand::Dispatch(TaskPickerTab::Current),
    );
    fixture.window.shell.close_task_picker();
    open_picker(&mut fixture).await;
    fixture
        .window
        .until("said the added task did not start", |shell| {
            matches!(notice(shell), Some(Notice::Failure(_)))
        })
        .await;
    let shell = &fixture.window.shell;
    assert!(shell.task_picker_shown());
    assert_eq!(
        notice(shell),
        Some(Notice::Failure(
            "Added BET-0011, but it did not start: the picker closed while pwf was adding it."
                .to_owned()
        ))
    );
    assert!(
        !fixture.tmux_calls().contains("pwf session"),
        "{}",
        fixture.tmux_calls()
    );
}
