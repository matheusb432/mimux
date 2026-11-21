//! Checks, in headless Chromium at phone size, that marking two tasks in a project's tasks sheet
//! and starting them runs one `pwf session` on both with the choices made: an isolated server
//! whose project `work` runs in a private tmux with a stand-in pwf, and whose tasks module holds
//! three of the project's tasks, which the check adds through pwf's services, and pwf's default
//! session settings, which run Codex.
//!
//! The check opens the project's main tab with its tasks sheet shown, holds the last of the listed
//! tasks and taps the first, which marks both, opens the panel, which lists both tasks and the
//! command, picks Claude and the most effort from their menus and turns the worktree snippet on,
//! and starts it; the stand-in pwf then records `session <first>,<last> -y -a claude -w:w -e max`,
//! the list's order rather than the order they were marked in, and the page shows the new
//! session. The middle task's own Start then begins with the choices the browser remembered.
//!
//! `just e2e-task-session` builds the debug application and runs it; a failure leaves a
//! screenshot, the page's accessibility tree, and the server log under
//! `.artifacts/task-session-check/`.

use std::{
    fs,
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result, bail, ensure};
use mimux_benchmarks::custom_report;
use mimux_browser_benchmarks::{
    app::{self, ServerProcess},
    browser::{self, Engine},
    tmux_project::{PROJECT_ID, PROJECT_NAME, TmuxProjectFixture},
};
use mimux_client::tasks_request;
use parking_lot::Mutex;
use playwright_rs::{
    expect,
    protocol::{AriaRole, ClickOptions, GetByRoleOptions, Locator, Page},
};
use pwf_wire::pb;

const MAIN_TAB_PATH: &str = "/workspaces/projects/wrk/1/terminal";
/// The main tab with its tasks sheet shown, as the workspace route writes it.
const MAIN_TAB_TASKS_PATH: &str = "/workspaces/projects/wrk/1/terminal?tasks=1";
/// The tasks the check adds, in the order pwf numbers them.
const TASK_TITLES: [&str; 3] = [
    "retry uploads that fail",
    "show upload progress",
    "remember the sort order",
];
/// Covers the request that starts the session, which waits for a new session's shell to draw.
const START_TIMEOUT: Duration = Duration::from_secs(20);
/// Longer than the half second a press must last to mark a task.
const HOLD_MILLISECONDS: f64 = 900.0;
/// What the check picks over pwf's defaults, as `pwf session` takes them after its tasks and
/// `-y`.
const CHOICE_WORDS: [&str; 5] = ["-a", "claude", "-w:w", "-e", "max"];

#[tokio::main]
async fn main() -> Result<()> {
    if let Some(reason) = app::built_app_missing_reason() {
        bail!(reason);
    }
    ensure!(
        Engine::from_env()? == Engine::Chromium,
        "the check needs Chromium: the tasks sheet follows task changes over WebTransport"
    );
    let started = Instant::now();
    let artifacts = custom_report::workspace_root()?.join(".artifacts/task-session-check");
    if artifacts.exists() {
        fs::remove_dir_all(&artifacts)?;
    }
    fs::create_dir_all(&artifacts)?;

    let (fixture, mut options) = TmuxProjectFixture::create("mimux-task-session-")?;
    options.log_path = Some(artifacts.join("server.log"));
    let server = app::start(options).await?;
    let tasks = add_tasks(&server, &fixture).await?;
    let session = browser::open().await?;
    let check = Check {
        server: &server,
        fixture: &fixture,
        page: &session.page,
        tasks: &tasks,
    };
    let outcome = check.run().await;
    if outcome.is_err() {
        let _ = session
            .page
            .screenshot_to_file(&artifacts.join("failure.png"), None)
            .await;
        if let Ok(tree) = session.page.aria_snapshot(None).await {
            let _ = fs::write(artifacts.join("failure-accessibility.yaml"), tree);
        }
    }
    let closed = session.close().await;
    drop(server);
    drop(fixture);
    outcome?;
    closed?;
    println!(
        "two marked tasks started one pwf session in {:.1?}",
        started.elapsed()
    );
    Ok(())
}

/// Gives the project a pwf task folder through pwf's project service, then adds the tasks of
/// [`TASK_TITLES`], returning their IDs in that order.
async fn add_tasks(server: &ServerProcess, fixture: &TmuxProjectFixture) -> Result<Vec<String>> {
    let channel = tonic::transport::Channel::from_shared(server.origin())?
        .connect()
        .await
        .context("connecting to the server for pwf's project service")?;
    let credential =
        mimux_infra::connections::read_host_credential(&server.data_home().join("mimux"))?;
    let authorization: tonic::metadata::MetadataValue<_> =
        format!("Bearer {}", credential.expose()).parse()?;
    let mut add_project = tasks_request(pb::AddProjectRequest {
        fields: Some(pb::ProjectFields {
            id: PROJECT_ID.to_owned(),
            title: PROJECT_NAME.to_owned(),
            source_kind: Some("directory".to_owned()),
            source_value: Some(path_text(fixture.project_directory())?),
            tasks_kind: "directory".to_owned(),
            tasks_path: path_text(&fixture.scratch_directory("tasks")?)?,
            obsidian_vault: None,
            snapshot_enabled: false,
        }),
    });
    add_project
        .metadata_mut()
        .insert("authorization", authorization.clone());
    pb::project_service_client::ProjectServiceClient::new(channel)
        .add_project(add_project)
        .await
        .context("adding the project's pwf settings")?;

    let mut created = Vec::new();
    let mut client = server.client().await?.tasks();
    for title in TASK_TITLES {
        let task = client
            .create_task(tasks_request(pb::CreateTaskRequest {
                project_id: PROJECT_ID.to_owned(),
                content: Some(pb::create_task_request::Content::Shorthand(
                    title.to_owned(),
                )),
                ..pb::CreateTaskRequest::default()
            }))
            .await
            .with_context(|| format!("adding the task {title:?}"))?
            .into_inner();
        created.push(task.id);
    }
    Ok(created)
}

struct Check<'run> {
    server: &'run ServerProcess,
    fixture: &'run TmuxProjectFixture,
    page: &'run Page,
    tasks: &'run [String],
}

impl Check<'_> {
    async fn run(&self) -> Result<()> {
        ensure!(
            self.tasks.len() == TASK_TITLES.len(),
            "the check adds {} tasks",
            TASK_TITLES.len()
        );
        let page_errors = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&page_errors);
        self.page
            .on_pageerror(move |error| {
                sink.lock().push(error);
                std::future::ready(Ok(()))
            })
            .await?;
        self.server.authorize(self.page).await?;
        self.page
            .goto(&self.server.url(MAIN_TAB_TASKS_PATH), None)
            .await?;
        let listed = self.listed_tasks().await?;
        let (Some(first), Some(last)) = (listed.first(), listed.last()) else {
            bail!("the sheet lists none of the tasks");
        };
        let marked = [last, first];
        self.mark_tasks(&marked).await?;
        let started = format!("{first},{last}");
        self.choose_and_start(&started, marked.len()).await?;
        let mut arguments = vec!["session", started.as_str(), "-y"];
        arguments.extend(CHOICE_WORDS);
        self.expect_pwf_invocation(&arguments).await?;
        self.expect_new_session_shown()
            .await
            .context("the page opens the session it started")?;
        let Some(unstarted) = listed.iter().find(|task| *task != first && *task != last) else {
            bail!("the sheet lists no third task");
        };
        self.expect_remembered_choices(unstarted)
            .await
            .context("a task's own Start begins with the choices last started")?;

        let errors = page_errors.lock().clone();
        ensure!(errors.is_empty(), "the page threw: {errors:?}");
        Ok(())
    }

    /// The check's tasks in the order the sheet lists them, once it lists them all.
    async fn listed_tasks(&self) -> Result<Vec<String>> {
        for task in self.tasks {
            expect(self.task_row(task))
                .to_be_visible()
                .await
                .with_context(|| format!("the sheet lists {task}"))?;
        }
        let items = self
            .page
            .get_by_role(AriaRole::Dialog, Some(named("Tasks")))
            .get_by_role(AriaRole::Listitem, None)
            .all_inner_texts()
            .await?;
        Ok(items
            .iter()
            .filter_map(|item| self.tasks.iter().find(|task| item.contains(task.as_str())))
            .cloned()
            .collect())
    }

    /// Holds the first of `tasks`, which marks it, then taps the others, which marks them too.
    async fn mark_tasks(&self, tasks: &[&String]) -> Result<()> {
        let Some((held, tapped)) = tasks.split_first() else {
            bail!("the check marks at least one task");
        };
        self.task_row(held)
            .click(Some(
                ClickOptions::builder().delay(HOLD_MILLISECONDS).build(),
            ))
            .await?;
        expect(self.task_row(held))
            .to_have_attribute("aria-pressed", "true")
            .await
            .with_context(|| format!("holding {held} marks it"))?;
        for task in tapped {
            self.task_row(task).click(None).await?;
            expect(self.task_row(task))
                .to_have_attribute("aria-pressed", "true")
                .await
                .with_context(|| format!("a tap marks {task} once a task is marked"))?;
        }
        Ok(())
    }

    /// Opens the panel, checks that it lists the `count` marked tasks and shows the command with
    /// pwf's defaults, picks [`CHOICE_WORDS`], checks the command again, and starts the session.
    async fn choose_and_start(&self, tasks: &str, count: usize) -> Result<()> {
        self.page
            .get_by_role(
                AriaRole::Button,
                Some(named(&format!("Start {count} tasks"))),
            )
            .click(None)
            .await?;
        let panel = self.page.get_by_role(
            AriaRole::Dialog,
            Some(named(&format!("One session on {count} tasks"))),
        );
        expect(panel.get_by_role(AriaRole::Listitem, None))
            .to_have_count(count)
            .await
            .context("the panel lists the marked tasks")?;
        expect(panel.get_by_text(&format!("pwf session {tasks} -y"), false))
            .to_be_visible()
            .await
            .context("the panel shows the command with pwf's defaults")?;
        self.pick_from_menu(&panel, "Agent", "claude").await?;
        self.pick_from_menu(&panel, "Effort", "max").await?;
        let worktree = panel.get_by_role(AriaRole::Button, Some(named("w worktree")));
        worktree.click(None).await?;
        expect(worktree)
            .to_have_attribute("aria-pressed", "true")
            .await
            .context("a tap turns the worktree snippet on")?;
        let command = format!("pwf session {tasks} -y {}", CHOICE_WORDS.join(" "));
        expect(panel.get_by_text(&command, false))
            .to_be_visible()
            .await
            .context("the panel shows the command with the choices made")?;
        panel
            .get_by_role(AriaRole::Button, Some(named("Start")))
            .click(None)
            .await?;
        Ok(())
    }

    /// Opens the menu of the panel's row named `row` and picks `value` from it.
    async fn pick_from_menu(&self, panel: &Locator, row: &str, value: &str) -> Result<()> {
        panel
            .get_by_role(
                AriaRole::Button,
                Some(GetByRoleOptions::default().name(row)),
            )
            .click(None)
            .await?;
        let menu = panel.get_by_role(AriaRole::Menu, Some(named(row)));
        menu.get_by_role(AriaRole::Menuitemradio, Some(named(value)))
            .click(None)
            .await
            .with_context(|| format!("picking {value} from the {row} menu"))?;
        expect(menu)
            .to_be_hidden()
            .await
            .with_context(|| format!("picking from the {row} menu closes it"))?;
        Ok(())
    }

    /// Opens `task`'s view, whose Start shows a panel with the command the last start's choices
    /// make for it.
    async fn expect_remembered_choices(&self, task: &str) -> Result<()> {
        let task_path = format!("{MAIN_TAB_PATH}?task={task}");
        self.page.goto(&self.server.url(&task_path), None).await?;
        self.page
            .get_by_role(AriaRole::Button, Some(named("Start")))
            .click(None)
            .await?;
        let panel = self
            .page
            .get_by_role(AriaRole::Dialog, Some(named(&format!("Start {task}"))));
        let command = format!("pwf session {task} -y {}", CHOICE_WORDS.join(" "));
        expect(panel.get_by_text(&command, false))
            .to_be_visible()
            .await?;
        Ok(())
    }

    /// The row of the task `id` in the sheet's list.
    fn task_row(&self, id: &str) -> Locator {
        self.page
            .get_by_role(AriaRole::Button, Some(GetByRoleOptions::default().name(id)))
    }

    /// Waits until the page shows a session of the project other than the one it started from.
    async fn expect_new_session_shown(&self) -> Result<()> {
        let started_from = [
            self.server.url(MAIN_TAB_PATH),
            self.server
                .url(&MAIN_TAB_PATH.replace("/wrk/1/", &format!("/wrk/{}:1/", app::MACHINE_NAME))),
        ];
        let project_root = self.server.url("/workspaces/projects/wrk/");
        let deadline = Instant::now() + START_TIMEOUT;
        loop {
            let url = self.page.url();
            let path = url.split('?').next().unwrap_or_default();
            if path.starts_with(&project_root)
                && path.ends_with("/terminal")
                && !started_from.iter().any(|started| started == path)
            {
                return Ok(());
            }
            if Instant::now() >= deadline {
                bail!("expected a new session of the project, but the page showed {url}");
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    /// Waits until the stand-in pwf has run once, with `arguments`.
    async fn expect_pwf_invocation(&self, arguments: &[&str]) -> Result<()> {
        let deadline = Instant::now() + START_TIMEOUT;
        loop {
            let invocations = self.fixture.stand_in_invocations("pwf")?;
            if !invocations.is_empty() {
                ensure!(
                    invocations == [arguments],
                    "pwf ran with {invocations:?}, not once with {arguments:?}"
                );
                return Ok(());
            }
            if Instant::now() >= deadline {
                bail!("pwf did not run within {START_TIMEOUT:?}");
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
}

fn named(name: &str) -> GetByRoleOptions {
    GetByRoleOptions::default().name(name).exact(true)
}

fn path_text(path: &std::path::Path) -> Result<String> {
    path.to_str()
        .map(str::to_owned)
        .with_context(|| format!("{} is not UTF-8", path.display()))
}
