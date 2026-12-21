//! Checks the phone app's companions in headless Chromium against an isolated server whose
//! project `work` runs on a private herdr-core with stand-ins for pwf and git-tools, and whose own
//! layout is the seeded gtl layout, so the controls change visibly when pwf's layout replaces it.
//!
//! On the project's second tab, the pwf action in the command palette starts the session's pwf
//! companion and shows it in the tab: the controls swap to pwf's layout, its action shows
//! pressed, the tab carries pwf's mark, the page stays on the tab, and the drawer lists no pwf
//! session; the action shows the session again. Showing the companion again finds pwf running;
//! pwf's layout's Escape ends pwf, and the session and the project's layout return in the tab.
//! After a reload the tab shows its session, and the action starts pwf again; clearing pwf's
//! layout in the layouts screen's Tools dialog, on a second page, gives the shown pwf the
//! project's layout, and choosing pwf's layout again restores it.
//! The seeded Mobile layout then opens Git and the scratch shell and returns to the same tab.
//!
//! `just e2e-tool-companions` builds the debug application and runs it; a failure leaves a
//! screenshot, the page's accessibility tree, and the server log under
//! `.artifacts/tool-companions-check/`.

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
    handles,
    herdr_project::HerdrProjectFixture,
    tmux_project::PROJECT_ID,
};
use mimux_client::request;
use mimux_wire::pb::{
    EnsureTerminalSessionRequest, GetTerminalLayoutsRequest, ProjectChanges, ProjectTerminalLayout,
    UpdateProjectRequest,
};
use parking_lot::Mutex;
use playwright_rs::{
    expect,
    protocol::{AriaRole, BrowserContext, GetByRoleOptions, Locator, Page, SelectOption},
};

const SECOND_TAB_PATH: &str = "/workspaces/projects/wrk/2/terminal";
/// The project's sessions the check starts: its main session and the second tab's.
const SESSIONS: [&str; 2] = ["work", "work-1"];
const PWF_COMPANION: &str = "pwf-work-1";
const LAYOUTS_PATH: &str = "/settings/terminal/layout";
/// The layout the project shows, whose keybar starts with gtl's action rather than pwf's.
const PROJECT_LAYOUT_TITLE: &str = "gtl";
const PWF_LAYOUT_TITLE: &str = "pwf";
/// Covers the request that starts the companion, which waits for its shell to draw, and the flip
/// that shows it.
const SWAP_TIMEOUT: Duration = Duration::from_secs(20);

#[tokio::main]
async fn main() -> Result<()> {
    if let Some(reason) = app::built_app_missing_reason() {
        bail!(reason);
    }
    ensure!(
        Engine::from_env()? == Engine::Chromium,
        "the check needs Chromium: activity, which tells the controls a tool is in front, rides WebTransport"
    );
    let started = Instant::now();
    let artifacts = custom_report::workspace_root()?.join(".artifacts/tool-companions-check");
    if artifacts.exists() {
        fs::remove_dir_all(&artifacts)?;
    }
    fs::create_dir_all(&artifacts)?;

    let (fixture, mut options) = HerdrProjectFixture::create("mimux-tool-companions-")?;
    options.log_path = Some(artifacts.join("server.log"));
    let server = app::start(options).await?;
    start_sessions(&server).await?;
    show_layout_in_project(&server, PROJECT_LAYOUT_TITLE).await?;
    let session = browser::open().await?;
    let check = Check {
        server: &server,
        page: &session.page,
        context: &session.context,
        fixture: &fixture,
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
        "the pwf, Git and scratch companions showed and returned in {:.1?}",
        started.elapsed()
    );
    Ok(())
}

async fn start_sessions(server: &ServerProcess) -> Result<()> {
    let client = server.client().await?;
    for session in SESSIONS {
        client
            .terminal_sessions()
            .ensure_terminal_session(request(EnsureTerminalSessionRequest {
                session_name: session.to_owned(),
                host: None,
            }))
            .await
            .with_context(|| format!("starting {session}"))?;
    }
    Ok(())
}

/// Gives the project the layout titled `title`, as its settings would.
async fn show_layout_in_project(server: &ServerProcess, title: &str) -> Result<()> {
    let client = server.client().await?;
    let layouts = client
        .terminal_actions()
        .get_terminal_layouts(request(GetTerminalLayoutsRequest {}))
        .await?
        .into_inner()
        .layouts;
    let layout = layouts
        .iter()
        .find(|layout| {
            layout
                .configuration
                .as_ref()
                .is_some_and(|configuration| configuration.title == title)
        })
        .with_context(|| format!("the server seeds no layout titled {title}"))?;
    client
        .projects()
        .update_project(request(UpdateProjectRequest {
            project_id: PROJECT_ID.to_owned(),
            changes: Some(ProjectChanges {
                terminal_layout: Some(ProjectTerminalLayout {
                    terminal_layout_id: Some(layout.terminal_layout_id),
                }),
                ..ProjectChanges::default()
            }),
            acknowledged_warnings: Vec::new(),
        }))
        .await?;
    Ok(())
}

struct Check<'run> {
    server: &'run ServerProcess,
    page: &'run Page,
    context: &'run BrowserContext,
    fixture: &'run HerdrProjectFixture,
}

impl Check<'_> {
    async fn run(&self) -> Result<()> {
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
            .goto(&self.server.url(SECOND_TAB_PATH), None)
            .await?;
        self.expect_project_layout()
            .await
            .context("the project's tab shows the project's layout")?;

        self.pwf_shows_in_the_tab_and_returns().await?;
        self.pwf_exit_returns_to_the_session().await?;
        self.reload_shows_the_session().await?;
        self.tools_dialog_clears_and_sets_pwf_layout().await?;
        ensure!(
            self.fixture
                .stand_in_invocations("pwf")?
                .iter()
                .all(|arguments| arguments == &["tui", PROJECT_ID]),
            "pwf started on the project"
        );
        self.mobile_shortcuts_return_to_the_session().await?;

        let errors = page_errors.lock().clone();
        ensure!(errors.is_empty(), "the page threw: {errors:?}");
        Ok(())
    }

    /// pwf's action shows the session's pwf companion in its tab with pwf's layout and mark,
    /// lists no pwf session in the drawer, and shows the session again.
    async fn pwf_shows_in_the_tab_and_returns(&self) -> Result<()> {
        self.palette_action("pwf").await?;
        self.expect_pwf_layout()
            .await
            .context("pwf's layout replaces the project's once its companion shows")?;
        expect(self.companion_mark())
            .to_have_text("pwf")
            .await
            .context("the tab carries pwf's mark")?;
        self.expect_workspace_url(SECOND_TAB_PATH).await?;

        let drawer = self.page.locator(".ui-tab-rail-drawer-trigger");
        drawer.click(None).await?;
        let companion = self.page.locator(format!(
            r#".terminal-project-sessions :is([data-tab-name="{PWF_COMPANION}"], [data-tab-name$=": {PWF_COMPANION}"])"#
        ));
        expect(companion)
            .to_have_count(0)
            .await
            .context("the drawer lists no pwf session")?;
        drawer.click(None).await?;

        self.keybar_button("pwf").click(None).await?;
        self.expect_project_layout()
            .await
            .context("pwf's action shows the session again")?;
        expect(self.companion_mark()).to_have_count(0).await?;
        Ok(())
    }

    /// Showing the companion again finds pwf running; its layout's Escape ends it, and the
    /// session and the project's layout return in the tab.
    async fn pwf_exit_returns_to_the_session(&self) -> Result<()> {
        self.palette_action("pwf").await?;
        self.expect_pwf_layout().await?;
        ensure!(
            self.fixture.stand_in_invocations("pwf")?.len() == 1,
            "showing the companion again starts no second pwf"
        );
        self.keybar_button("pwf escape").click(None).await?;
        expect(self.keybar_button(PROJECT_LAYOUT_TITLE))
            .with_timeout(SWAP_TIMEOUT)
            .to_be_visible()
            .await
            .context("the project's layout returns once pwf exits")?;
        expect(self.companion_mark()).to_have_count(0).await?;
        self.expect_workspace_url(SECOND_TAB_PATH).await
    }

    /// After a reload the tab shows its session, and pwf's action starts pwf again.
    async fn reload_shows_the_session(&self) -> Result<()> {
        self.page.reload(None).await?;
        self.expect_project_layout().await?;
        self.palette_action("pwf").await?;
        self.expect_pwf_layout()
            .await
            .context("the action starts pwf again after it exited")?;
        self.expect_pwf_runs(2).await.context("pwf started again")?;
        Ok(())
    }

    /// With pwf's companion shown, clearing pwf's layout in the Tools dialog of another page gives
    /// the tab the project's layout, and choosing pwf's layout again restores it.
    async fn tools_dialog_clears_and_sets_pwf_layout(&self) -> Result<()> {
        let layouts = self.context.new_page().await?;
        layouts.goto(&self.server.url(LAYOUTS_PATH), None).await?;
        layouts
            .get_by_role(AriaRole::Button, Some(named("Tools")))
            .click(None)
            .await?;
        let pwf_layout = layouts.get_by_role(AriaRole::Combobox, Some(named("pwf layout")));
        pwf_layout
            .select_option(SelectOption::Label("The tab's own layout".to_owned()), None)
            .await?;
        self.page.bring_to_front().await?;
        expect(self.keybar_button(PROJECT_LAYOUT_TITLE))
            .with_timeout(SWAP_TIMEOUT)
            .to_be_visible()
            .await
            .context("without a layout of its own, the shown pwf shows the project's layout")?;

        layouts.bring_to_front().await?;
        pwf_layout
            .select_option(SelectOption::Label(PWF_LAYOUT_TITLE.to_owned()), None)
            .await?;
        self.page.bring_to_front().await?;
        self.expect_pwf_layout()
            .await
            .context("choosing pwf's layout again shows it while pwf shows")?;
        layouts.close().await?;
        Ok(())
    }

    async fn mobile_shortcuts_return_to_the_session(&self) -> Result<()> {
        show_layout_in_project(self.server, "Mobile").await?;
        self.page.reload(None).await?;
        let controls = self.page.locator(".terminal-controls-overlay");
        let scratch = controls.get_by_role(AriaRole::Button, Some(named("Mobile Alt+W")));
        expect(scratch.clone()).to_be_visible().await?;

        controls
            .get_by_role(AriaRole::Button, Some(named("gtl")))
            .click(None)
            .await?;
        expect(self.companion_mark())
            .with_timeout(SWAP_TIMEOUT)
            .to_have_text("gtl")
            .await
            .context("Mobile opens Git in the same tab")?;
        expect(self.keybar_button("gtl"))
            .to_have_attribute("aria-pressed", "true")
            .await?;
        self.keybar_button("gtl").click(None).await?;
        expect(self.companion_mark()).to_have_count(0).await?;

        scratch.click(None).await?;
        expect(self.companion_mark())
            .with_timeout(SWAP_TIMEOUT)
            .to_contain_text("scratch")
            .await
            .context("Mobile Alt+W opens the scratch shell")?;
        self.keybar_button("Mobile Alt+W").click(None).await?;
        expect(self.companion_mark())
            .to_have_count(0)
            .await
            .context("Mobile Alt+W returns to the session")?;
        self.expect_workspace_url(SECOND_TAB_PATH).await
    }

    /// Activates the command palette's action named `name`.
    async fn palette_action(&self, name: &str) -> Result<()> {
        self.page
            .get_by_test_id(handles::TERMINAL_COMMAND_PALETTE.value())
            .click(None)
            .await?;
        self.page
            .get_by_role(AriaRole::Group, Some(named("Command palette actions")))
            .get_by_role(AriaRole::Button, Some(named(name)))
            .click(None)
            .await?;
        Ok(())
    }

    /// Waits until pwf's stand-in has run `count` times.
    async fn expect_pwf_runs(&self, count: usize) -> Result<()> {
        let deadline = Instant::now() + SWAP_TIMEOUT;
        loop {
            let runs = self.fixture.stand_in_invocations("pwf")?.len();
            if runs == count {
                return Ok(());
            }
            if Instant::now() >= deadline {
                bail!("pwf ran {runs} times rather than {count}");
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    /// The tabs' marks for the companions they show; only the second tab shows one here.
    fn companion_mark(&self) -> Locator {
        self.page.locator(".terminal-tab-scratch")
    }

    fn keybar_button(&self, name: &str) -> Locator {
        self.page
            .get_by_test_id(handles::TERMINAL_KEYBAR.value())
            .get_by_role(AriaRole::Button, Some(named(name)))
    }

    /// The project's layout: gtl's action on the keybar, and no pwf action there.
    async fn expect_project_layout(&self) -> Result<()> {
        expect(self.keybar_button(PROJECT_LAYOUT_TITLE))
            .to_be_visible()
            .await?;
        expect(self.keybar_button("pwf")).to_have_count(0).await?;
        Ok(())
    }

    /// pwf's layout, whose keybar starts with pwf's action, pressed while its companion shows.
    async fn expect_pwf_layout(&self) -> Result<()> {
        expect(self.keybar_button("pwf"))
            .with_timeout(SWAP_TIMEOUT)
            .to_have_attribute("aria-pressed", "true")
            .await?;
        Ok(())
    }

    /// Waits until the page shows the workspace `path`, whose slot may name the server's machine,
    /// as the app names a tab once it learns the machine's name.
    async fn expect_workspace_url(&self, path: &str) -> Result<()> {
        let accepted = [
            self.server.url(path),
            self.server.url(&machine_slot_path(path)),
        ];
        let deadline = Instant::now() + SWAP_TIMEOUT;
        loop {
            let url = self.page.url();
            if accepted.contains(&url) {
                return Ok(());
            }
            if Instant::now() >= deadline {
                bail!("expected the page at {accepted:?}, but it showed {url}");
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }
}

fn named(name: &str) -> GetByRoleOptions {
    GetByRoleOptions::default().name(name).exact(true)
}

/// `path` with its workspace slot naming the server's machine, such as `benchmark-host:2`.
fn machine_slot_path(path: &str) -> String {
    let mut segments: Vec<String> = path.split('/').map(str::to_owned).collect();
    if let Some(slot) = segments.get_mut(4) {
        *slot = format!("{}:{slot}", app::MACHINE_NAME);
    }
    segments.join("/")
}
