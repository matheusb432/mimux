#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

//! Drives the session window's task picker through the window shell and the desktop task against
//! a real server and its tasks module, as the GTK window forwards keys to it; see [`Fixture`] for
//! the profiles, projects, and sessions. Typed commands land in the stub multiplexer's `calls`.

use mimux_gui::window_shell::{
    WindowShell,
    palette::Notice,
    task_picker::{
        TaskPickerCommand, TaskPickerCommandLine, TaskPickerFetchState, TaskPickerField,
        TaskPickerPreview, TaskPickerRow, TaskPickerTab, TaskPickerView,
    },
};
use pwf_client::{PwfClient, pb};
use support::desktop::{Controller, Fixture, row, selected, shell_panes, shows, tab};

use crate::support;

/// pwf's session settings: the `g` snippet, Claude by default with an `alt` account, Opus at
/// xhigh.
const SESSION: &str = r#"agent = "claude"
model = "opus"
effort = "xhigh"

[accounts.claude]
alt = "claude-alt"

[snippets]
g = "Use git"
"#;

/// An active task as its ID, title, creation date, and its effort or priority line.
type TaskSeed = (&'static str, &'static str, &'static str, &'static str);

/// Each pwf project's ID, title, and active tasks: Alpha's, Beta's, and Zed's, which no mimux
/// project matches.
const PROJECTS: [(&str, &str, &[TaskSeed]); 3] = [
    (
        "ALP",
        "Alpha",
        &[("ALP-0002", "draw the chart", "2026-03-04", "effort: low")],
    ),
    (
        "BET",
        "Beta",
        &[(
            "BET-0010",
            "ship the export",
            "2026-03-03",
            "priority: high",
        )],
    ),
    ("ZED", "Zed", &[("ZED-0001", "elsewhere", "2026-03-05", "")]),
];

/// The tasks module of the fixture's server.
async fn pwf(fixture: &Fixture) -> PwfClient {
    let endpoint = mimux_local_transport::LocalEndpoint::from_runtime_directory(
        fixture.server.root().join("xdg-runtime").join("mimux"),
        mimux_local_transport::ConfiguredServerPort::try_new(fixture.server.port()).unwrap(),
    )
    .unwrap();
    PwfClient::connect(&endpoint).await.unwrap()
}

/// Gives the fixture's tasks module pwf's session settings and [`PROJECTS`] with their tasks.
async fn seed_tasks(fixture: &Fixture) {
    let settings = fixture.server.root().join("xdg-config").join("pwf");
    std::fs::create_dir_all(&settings).unwrap();
    std::fs::write(settings.join("session.toml"), SESSION).unwrap();
    let client = pwf(fixture).await;
    for (id, title, tasks) in PROJECTS {
        let directory = tasks_directory(fixture, id);
        std::fs::create_dir_all(&directory).unwrap();
        for (task, task_title, created, grade) in tasks {
            std::fs::write(
                directory.join(format!("{task}.md")),
                format!(
                    "---\nid: {task}\nstatus: active\ntitle: {task_title}\n\
                     created_at: {created}T10:00:00-03:00\n{grade}\n---\n\nGoals\n"
                ),
            )
            .unwrap();
        }
        client
            .project()
            .add_project(pb::AddProjectRequest {
                fields: Some(pb::ProjectFields {
                    id: id.to_owned(),
                    title: title.to_owned(),
                    tasks_kind: "directory".to_owned(),
                    tasks_path: directory.display().to_string(),
                    ..Default::default()
                }),
            })
            .await
            .unwrap();
    }
}

fn tasks_directory(fixture: &Fixture, project: &str) -> std::path::PathBuf {
    fixture.server.root().join("pwf-tasks").join(project)
}

/// Keeps pwf from writing Beta's tasks while `refused`, so an add there fails.
fn refuse_beta_adds(fixture: &Fixture, refused: bool) {
    use std::os::unix::fs::PermissionsExt as _;

    let mode = if refused { 0o555 } else { 0o755 };
    std::fs::set_permissions(
        tasks_directory(fixture, "BET"),
        std::fs::Permissions::from_mode(mode),
    )
    .unwrap();
}

/// The IDs of Beta's tasks titled `title`.
fn beta_tasks_titled(fixture: &Fixture, title: &str) -> Vec<String> {
    std::fs::read_dir(tasks_directory(fixture, "BET"))
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| {
            std::fs::read_to_string(entry.path()).is_ok_and(|text| {
                text.lines()
                    .any(|line| line.starts_with("title:") && line.contains(title))
            })
        })
        .filter_map(|entry| Some(entry.path().file_stem()?.to_str()?.to_owned()))
        .collect()
}

/// Starts the desktop on `Work`, whose tabs show `beta` before `alpha`, with the panes stubbed
/// and pwf's projects in the server's tasks module.
async fn start() -> Fixture {
    let mut fixture = Box::pin(Fixture::start_with(shell_panes, "")).await;
    seed_tasks(&fixture).await;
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
    std::fs::write(
        fixture.server.root().join("xdg-config/pwf/session.toml"),
        "agent = \"invented\"\n",
    )
    .unwrap();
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
    let reason = match &shown.fetch {
        TaskPickerFetchState::Failed(reason) => reason.clone(),
        other => format!("{other:?}"),
    };
    assert!(
        reason.contains("could not be read: pwf failed: user settings at")
            && reason.contains("session.toml are invalid"),
        "{reason}"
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
        beta_tasks_titled(&fixture, "tile cache"),
        Vec::<String>::new(),
        "a draft adds nothing"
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
    assert_eq!(beta_tasks_titled(&fixture, "tile cache"), ["BET-0011"]);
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
    assert!(
        rows(shell).contains(&"BET-0011".to_owned()),
        "the reading after the add lists the new task: {:?}",
        rows(shell)
    );
    assert!(!fixture.tmux_calls().contains("pwf session"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_failed_add_says_why_and_its_retry_adds_the_task_once() {
    let mut fixture = start().await;
    open_picker(&mut fixture).await;
    search(&mut fixture, "tile cache");
    refuse_beta_adds(&fixture, true);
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
    let reason = match notice(&fixture.window.shell) {
        Some(Notice::Failure(reason)) => reason,
        other => format!("{other:?}"),
    };
    assert!(
        reason.starts_with("The new task was not added: pwf failed:"),
        "{reason}"
    );

    refuse_beta_adds(&fixture, false);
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
    let added = beta_tasks_titled(&fixture, "tile cache");
    assert_eq!(added.len(), 1, "{added:?}");
    // The refused add reserved its ID before pwf could write the file.
    assert_eq!(typed(&fixture, &format!("pwf session {} -y", added[0])), 1);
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
