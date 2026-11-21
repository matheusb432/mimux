//! Checks the phone app's pwf tab in headless Chromium against an isolated server whose project
//! `work` runs in a private tmux with stand-ins for pwf and git-tools, and whose own layout is the
//! seeded gtl layout, so the controls change visibly when pwf's layout replaces it.
//!
//! From the project's second tab, the pwf action in the command palette opens the project's pwf
//! tab and starts pwf there: the controls swap to pwf's layout once pwf is in front, its action
//! shows pressed, the drawer lists the tab, and the action returns to the second tab. pwf's
//! layout's Escape ends pwf, and the project's layout returns while the pwf tab stays shown;
//! after a reload, the action returns to the project's main tab instead. Opening the tab again
//! starts pwf again; clearing pwf's layout in the layouts screen's Tools dialog, on a second
//! page, gives the running pwf the project's layout, and choosing pwf's layout again restores it.
//!
//! `just e2e-tool-tabs` builds the debug application and runs it; a failure leaves a screenshot,
//! the page's accessibility tree, and the server log under `.artifacts/tool-tabs-check/`.

#[path = "tool_tabs_check/fixture.rs"]
mod fixture;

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
};
use mimux_client::request;
use mimux_wire::pb::{
    GetTerminalLayoutsRequest, ProjectChanges, ProjectTerminalLayout, UpdateProjectRequest,
};
use parking_lot::Mutex;
use playwright_rs::{
    expect,
    protocol::{AriaRole, BrowserContext, GetByRoleOptions, Locator, Page, SelectOption},
};

use self::fixture::{Fixture, PROJECT_ID};

const SECOND_TAB_PATH: &str = "/workspaces/projects/wrk/2/terminal";
const MAIN_TAB_PATH: &str = "/workspaces/projects/wrk/1/terminal";
const PWF_TAB_PATH: &str = "/workspaces/projects/wrk/pwf/terminal";
const PWF_TAB_SESSION: &str = "work-pwf";
const LAYOUTS_PATH: &str = "/settings/terminal/layout";
/// The layout the project shows, whose keybar starts with gtl's action rather than pwf's.
const PROJECT_LAYOUT_TITLE: &str = "gtl";
const PWF_LAYOUT_TITLE: &str = "pwf";
/// Covers the request that opens the tab, which waits for a new session's shell to draw.
const NAVIGATION_TIMEOUT: Duration = Duration::from_secs(15);
/// Covers the periodic pane scan that notices the tool in front and the frame that reports it.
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
    let artifacts = custom_report::workspace_root()?.join(".artifacts/tool-tabs-check");
    if artifacts.exists() {
        fs::remove_dir_all(&artifacts)?;
    }
    fs::create_dir_all(&artifacts)?;

    let (fixture, mut options) = Fixture::create()?;
    options.log_path = Some(artifacts.join("server.log"));
    let server = app::start(options).await?;
    show_layout_in_project(&server, PROJECT_LAYOUT_TITLE).await?;
    let session = browser::open().await?;
    let check = Check {
        server: &server,
        page: &session.page,
        context: &session.context,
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
        "the pwf tab opened, returned, and swapped controls in {:.1?}",
        started.elapsed()
    );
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

        self.pwf_opens_and_returns().await?;
        self.pwf_exit_restores_the_project_layout().await?;
        self.reload_returns_to_the_main_tab().await?;
        self.tools_dialog_clears_and_sets_pwf_layout().await?;

        let errors = page_errors.lock().clone();
        ensure!(errors.is_empty(), "the page threw: {errors:?}");
        Ok(())
    }

    /// pwf's action opens the project's pwf tab with pwf in front and its layout shown, the
    /// drawer lists the tab, and the action returns to the tab it opened from.
    async fn pwf_opens_and_returns(&self) -> Result<()> {
        self.palette_action("pwf").await?;
        self.expect_workspace_url(PWF_TAB_PATH).await?;
        self.expect_pwf_layout()
            .await
            .context("pwf's layout replaces the project's once pwf is in front")?;

        let drawer = self.page.locator(".ui-tab-rail-drawer-trigger");
        drawer.click(None).await?;
        let pwf_tab = self.page.locator(format!(
            r#".terminal-project-sessions :is([data-tab-name="{PWF_TAB_SESSION}"], [data-tab-name$=": {PWF_TAB_SESSION}"])"#
        ));
        expect(pwf_tab.clone())
            .to_contain_text("pwf")
            .await
            .context("the drawer lists the pwf tab under the tool's name")?;
        drawer.click(None).await?;

        self.keybar_button("pwf").click(None).await?;
        self.expect_workspace_url(SECOND_TAB_PATH)
            .await
            .context("pwf's action returns to the tab it opened from")?;
        self.expect_project_layout().await
    }

    /// Opening the tab again finds pwf running; its layout's Escape ends it, and the project's
    /// layout returns while the pwf tab stays shown.
    async fn pwf_exit_restores_the_project_layout(&self) -> Result<()> {
        self.palette_action("pwf").await?;
        self.expect_workspace_url(PWF_TAB_PATH).await?;
        self.expect_pwf_layout().await?;
        self.keybar_button("pwf escape").click(None).await?;
        expect(self.keybar_button(PROJECT_LAYOUT_TITLE))
            .with_timeout(SWAP_TIMEOUT)
            .to_be_visible()
            .await
            .context("the project's layout returns once pwf exits")?;
        self.expect_workspace_url(PWF_TAB_PATH).await
    }

    /// After a reload the page no longer knows which tab opened the pwf tab, so pwf's action
    /// returns to the project's main tab.
    async fn reload_returns_to_the_main_tab(&self) -> Result<()> {
        self.page.reload(None).await?;
        self.expect_project_layout().await?;
        self.palette_action("pwf").await?;
        self.expect_workspace_url(MAIN_TAB_PATH)
            .await
            .context("after a reload, pwf's action returns to the project's main tab")
    }

    /// With pwf running in its tab, clearing pwf's layout in the Tools dialog of another page
    /// gives the tab the project's layout, and choosing pwf's layout again restores it.
    async fn tools_dialog_clears_and_sets_pwf_layout(&self) -> Result<()> {
        self.palette_action("pwf").await?;
        self.expect_workspace_url(PWF_TAB_PATH).await?;
        self.expect_pwf_layout()
            .await
            .context("opening the tab starts pwf again after it exited")?;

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
            .context("without a layout of its own, running pwf shows the project's layout")?;

        layouts.bring_to_front().await?;
        pwf_layout
            .select_option(SelectOption::Label(PWF_LAYOUT_TITLE.to_owned()), None)
            .await?;
        self.page.bring_to_front().await?;
        self.expect_pwf_layout()
            .await
            .context("choosing pwf's layout again shows it while pwf runs")?;
        layouts.close().await?;
        Ok(())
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

    /// pwf's layout, whose keybar starts with pwf's action, pressed while its tab shows.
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
        let deadline = Instant::now() + NAVIGATION_TIMEOUT;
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

/// `path` with its workspace slot naming the server's machine, such as `benchmark-host:pwf`.
fn machine_slot_path(path: &str) -> String {
    let mut segments: Vec<String> = path.split('/').map(str::to_owned).collect();
    if let Some(slot) = segments.get_mut(4) {
        *slot = format!("{}:{slot}", app::MACHINE_NAME);
    }
    segments.join("/")
}
