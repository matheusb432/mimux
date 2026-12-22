//! Writes screenshots of `mimux-server demo` for the README, in headless Chromium: Home at phone
//! size with the sample agents in English and Brazilian Portuguese, a sample project's terminal, a
//! file preview, and a project's terminal in a desktop-sized window.
//!
//! The demo runs as people run it, under a home and temporary directory of its own, and its setup
//! link pairs the phone-sized browser; each later one takes the cookie of the browser before it.
//!
//! `just demo-screenshots` builds the debug application and runs it; it writes `home.png`,
//! `home.pt-BR.png`, `terminal.png`, `files.png`, and `desktop.png`, and on failure the page's
//! screenshot and accessibility tree, under the directory its first argument names,
//! `.artifacts/demo/` by default.

use std::{
    fs,
    io::{BufRead as _, BufReader},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result, bail, ensure};
use mimux_benchmarks::custom_report;
use mimux_browser_benchmarks::{
    app,
    browser::{self, Engine},
    handles, terminal,
};
use mimux_models::connections::SETUP_URL_FRAGMENT_PARAMETER;
use playwright_rs::{
    expect,
    protocol::{AriaRole, GetByRoleOptions, Locator, Page, Viewport},
};

/// A phone's viewport, drawn at twice its size so the pictures stay sharp.
const PHONE: Viewport = Viewport {
    width: 390,
    height: 844,
};
const DESKTOP: Viewport = Viewport {
    width: 1280,
    height: 800,
};
const PIXEL_RATIO: f64 = 2.0;
/// Bounds the demo's start, from migrating its database to its server's first connection.
const DEMO_START_WAIT: Duration = Duration::from_mins(1);
/// Bounds the demo's stop, from its server's shutdown to deleting its folder.
const DEMO_STOP_WAIT: Duration = Duration::from_secs(30);
/// How long a screen may take to show.
const SCREEN_WAIT_MAX: Duration = Duration::from_secs(20);
/// Lets transitions and the terminal's drawing finish, so each picture shows the screen at rest.
const SCREEN_SETTLE_WAIT: Duration = Duration::from_millis(800);

#[tokio::main]
async fn main() -> Result<()> {
    if let Some(reason) = app::built_app_missing_reason() {
        bail!(reason);
    }
    ensure!(
        Engine::from_env()? == Engine::Chromium,
        "the screenshots need Chromium: terminals stream over WebTransport"
    );
    let started = Instant::now();
    let artifacts = match std::env::args_os().nth(1) {
        Some(directory) => PathBuf::from(directory),
        None => custom_report::workspace_root()?.join(".artifacts/demo"),
    };
    fs::create_dir_all(&artifacts)?;
    let workspace = tempfile::tempdir()?;
    let mut demo = Demo::start(workspace.path())?;
    let captured = match demo.setup_link() {
        Ok(link) => capture(&link, &artifacts).await,
        Err(error) => Err(error),
    };
    let stopped = demo.stop();
    captured?;
    stopped?;
    println!(
        "wrote the demo's screenshots to {} in {:.1?}",
        artifacts.display(),
        started.elapsed()
    );
    Ok(())
}

async fn capture(link: &str, artifacts: &Path) -> Result<()> {
    let phone =
        browser::open_with(|options| options.viewport(PHONE).device_scale_factor(PIXEL_RATIO))
            .await?;
    let captured = capture_phone(&phone.page, link, artifacts).await;
    keep_failure(&phone.page, artifacts, "phone", captured.is_err()).await;
    let cookies = phone.context.cookies(None).await;
    let closed = phone.close().await;
    captured?;
    closed?;
    let cookies = cookies.context("reading the paired browser's cookie")?;
    let origin = link.split_once('#').map_or(link, |(origin, _)| origin);
    let portuguese = browser::open_with(|options| {
        options
            .viewport(PHONE)
            .device_scale_factor(PIXEL_RATIO)
            .locale("pt-BR".to_owned())
    })
    .await?;
    portuguese.context.add_cookies(&cookies).await?;
    let captured = capture_home_in_portuguese(&portuguese.page, origin, artifacts).await;
    keep_failure(&portuguese.page, artifacts, "portuguese", captured.is_err()).await;
    let cookies = portuguese.context.cookies(None).await;
    let closed = portuguese.close().await;
    captured?;
    closed?;
    let cookies = cookies.context("reading the Portuguese browser's cookie")?;
    let desktop = browser::open_with(|options| {
        options
            .viewport(DESKTOP)
            .device_scale_factor(PIXEL_RATIO)
            .is_mobile(false)
            .has_touch(false)
    })
    .await?;
    desktop.context.add_cookies(&cookies).await?;
    let captured = capture_desktop(&desktop.page, origin, artifacts).await;
    keep_failure(&desktop.page, artifacts, "desktop", captured.is_err()).await;
    let closed = desktop.close().await;
    captured?;
    closed
}

async fn capture_phone(page: &Page, link: &str, artifacts: &Path) -> Result<()> {
    page.goto(link, None).await?;
    visible(button(page, "Allow once")).await?;
    screenshot(page, artifacts, "home").await?;

    open_project_terminal(page).await?;
    run_in_terminal(page, "ls", "Cargo.toml").await?;
    run_in_terminal(page, "head -12 src/list.rs", "pub struct TodoList").await?;
    screenshot(page, artifacts, "terminal").await?;

    button(page, "Profile overview").click(None).await?;
    button(page, "Browse files").click(None).await?;
    button(page, "todo-app").first().click(None).await?;
    button(page, "README.md").first().click(None).await?;
    visible(page.get_by_role(
        AriaRole::Heading,
        Some(GetByRoleOptions::default().name("Roadmap")),
    ))
    .await?;
    screenshot(page, artifacts, "files").await
}

async fn capture_home_in_portuguese(page: &Page, origin: &str, artifacts: &Path) -> Result<()> {
    page.goto(origin, None).await?;
    visible(button(page, "Permitir uma vez")).await?;
    screenshot(page, artifacts, "home.pt-BR").await
}

async fn capture_desktop(page: &Page, origin: &str, artifacts: &Path) -> Result<()> {
    page.goto(origin, None).await?;
    visible(button(page, "Allow once")).await?;
    open_project_terminal(page).await?;
    run_in_terminal(page, "cat README.md", "Sort by due date").await?;
    screenshot(page, artifacts, "desktop").await
}

/// Opens the Todo app project from Home, which shows its terminal.
async fn open_project_terminal(page: &Page) -> Result<()> {
    button(page, "Todo app").first().click(None).await?;
    visible(page.locator(handles::TERM_HOST)).await?;
    terminal::expect_output_contains(page, "demo:~/projects/todo-app$").await
}

/// Runs `command` and waits for `output`, so the next command's echo follows it.
async fn run_in_terminal(page: &Page, command: &str, output: &str) -> Result<()> {
    page.keyboard().type_text(command, None).await?;
    page.keyboard().press("Enter", None).await?;
    terminal::expect_output_contains(page, output).await
}

fn button(page: &Page, name: &str) -> Locator {
    page.get_by_role(
        AriaRole::Button,
        Some(GetByRoleOptions::default().name(name)),
    )
}

async fn visible(locator: Locator) -> Result<()> {
    expect(locator)
        .with_timeout(SCREEN_WAIT_MAX)
        .to_be_visible()
        .await?;
    Ok(())
}

async fn screenshot(page: &Page, artifacts: &Path, name: &str) -> Result<()> {
    tokio::time::sleep(SCREEN_SETTLE_WAIT).await;
    page.screenshot_to_file(&artifacts.join(format!("{name}.png")), None)
        .await?;
    Ok(())
}

/// Keeps a failed browser's screenshot and accessibility tree, named after `browser`.
async fn keep_failure(page: &Page, artifacts: &Path, browser: &str, failed: bool) {
    if !failed {
        return;
    }
    let _ = page
        .screenshot_to_file(&artifacts.join(format!("failure-{browser}.png")), None)
        .await;
    if let Ok(tree) = page.aria_snapshot(None).await {
        let _ = fs::write(
            artifacts.join(format!("failure-{browser}-accessibility.yaml")),
            tree,
        );
    }
}

/// `mimux-server demo` on a free port, with a home, configuration, data, and temporary directory
/// under `workspace`, stopped as Ctrl-C would stop it.
struct Demo(Child);

impl Demo {
    fn start(workspace: &Path) -> Result<Self> {
        let server = app::server_exe().context("locating mimux-server")?;
        let directory = |name: &str| -> Result<PathBuf> {
            let path = workspace.join(name);
            fs::create_dir_all(&path)?;
            Ok(path)
        };
        let mut command = Command::new(server);
        command
            .args(["demo", "--port", "0"])
            .env_clear()
            .envs(std::env::vars_os().filter(|(name, _)| {
                ["PATH", "LANG", "RUST_BACKTRACE"].contains(&name.to_str().unwrap_or_default())
            }))
            .env("HOME", directory("home")?)
            .env("XDG_CONFIG_HOME", directory("config")?)
            .env("XDG_DATA_HOME", directory("data")?)
            .env("XDG_STATE_HOME", directory("state")?)
            .env("XDG_CACHE_HOME", directory("cache")?)
            .env("TMPDIR", directory("tmp")?)
            .current_dir(workspace)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());
        Ok(Self(command.spawn().context("starting the demo")?))
    }

    /// Reads the demo's output until it prints its setup link.
    fn setup_link(&mut self) -> Result<String> {
        let stdout = self.0.stdout.take().context("reading the demo's output")?;
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            let _ = BufReader::new(stdout)
                .lines()
                .try_for_each(|line| sender.send(line));
        });
        let marker = format!("#{SETUP_URL_FRAGMENT_PARAMETER}=");
        let deadline = Instant::now() + DEMO_START_WAIT;
        loop {
            let line = receiver
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .context("the demo printed no setup link")??;
            if let Some(link) = line
                .split_whitespace()
                .find(|word| word.starts_with("http://") && word.contains(&marker))
            {
                return Ok(link.to_owned());
            }
        }
    }

    fn stop(&mut self) -> Result<()> {
        let _ = Command::new("kill").arg(self.0.id().to_string()).status();
        let deadline = Instant::now() + DEMO_STOP_WAIT;
        while self.0.try_wait()?.is_none() {
            if Instant::now() >= deadline {
                let _ = self.0.kill();
                let _ = self.0.wait();
                bail!("the demo did not stop within {DEMO_STOP_WAIT:?}");
            }
            thread::sleep(Duration::from_millis(50));
        }
        Ok(())
    }
}

impl Drop for Demo {
    fn drop(&mut self) {
        if matches!(self.0.try_wait(), Ok(None)) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}
