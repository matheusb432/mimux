//! Two Chromium pages share a private herdr-core session. Check the PTY's final cell on
//! both screens as ownership changes, including through a split Kitty image during resize.

use std::{
    fs,
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result, bail, ensure};
use mimux_benchmarks::custom_report;
use mimux_browser_benchmarks::{
    app::{self, ServerProcess},
    browser::{self, Engine},
    handles,
    herdr_project::HerdrProjectFixture,
    terminal,
    tmux_project::PROJECT_ID,
};
use mimux_client::request;
use mimux_wire::pb::{RunTerminalCommandRequest, run_terminal_command_request::Target};
use playwright_rs::protocol::{Page, Viewport};

const WIDE: Viewport = Viewport {
    width: 1280,
    height: 1080,
};
const URL: &str = "/workspaces/projects/wrk/1/terminal";

#[tokio::main]
async fn main() -> Result<()> {
    if let Some(reason) = app::built_app_missing_reason() {
        bail!(reason);
    }
    ensure!(
        Engine::from_env()? == Engine::Chromium,
        "terminal streams need Chromium WebTransport"
    );
    let artifacts = custom_report::workspace_root()?.join(".artifacts/terminal-shared-check");
    if artifacts.exists() {
        fs::remove_dir_all(&artifacts)?;
    }
    fs::create_dir_all(&artifacts)?;
    let (fixture, mut options) = HerdrProjectFixture::create("mimux-terminal-shared-")?;
    fs::write(
        fixture.project_directory().join("grid.py"),
        include_str!("terminal_shared_check/grid.py"),
    )?;
    options.log_path = Some(artifacts.join("server.log"));
    let server = app::start(options).await?;
    server
        .client()
        .await?
        .terminal_sessions()
        .run_terminal_command(request(RunTerminalCommandRequest {
            target: Some(Target::ProjectId(PROJECT_ID.to_owned())),
            command: "python3 -I grid.py".to_owned(),
            ..RunTerminalCommandRequest::default()
        }))
        .await?;
    let session = browser::open().await?;
    let wide = &session.page;
    let phone = session.context.new_page().await?;
    let outcome = run(&server, wide, &phone).await;
    if outcome.is_err() {
        save_failure(&artifacts, "wide", wide).await;
        save_failure(&artifacts, "phone", &phone).await;
    }
    let closed = session.close().await;
    drop(server);
    drop(fixture);
    outcome?;
    closed?;
    println!(
        "The visible phone kept its grid through typing and image output. The desktop recovered its size on detach."
    );
    Ok(())
}

async fn save_failure(artifacts: &std::path::Path, name: &str, page: &Page) {
    let _ = page
        .screenshot_to_file(&artifacts.join(format!("{name}.png")), None)
        .await;
    if let Ok(rows) = terminal::rows(page)
        .locator(":scope > div")
        .all_text_contents()
        .await
    {
        let _ = fs::write(artifacts.join(format!("{name}.txt")), rows.join("\n"));
    }
}

async fn run(server: &ServerProcess, wide: &Page, phone: &Page) -> Result<()> {
    server.authorize(wide).await?;
    wide.set_viewport_size(WIDE).await?;
    let url = server.url(URL);
    wide.goto(&url, None).await?;
    let desktop_grid = grid(wide, "attached", |cols, _| cols > 110).await?;
    phone.goto(&url, None).await?;
    let phone_grid = grid(phone, "attached", |cols, _| cols < desktop_grid.0).await?;
    grid(wide, "attached", |cols, rows| (cols, rows) == phone_grid).await?;

    for (page, key, stage) in [(wide, "w", "wide"), (phone, "p", "phone")] {
        page.locator(handles::TERM_HOST)
            .locator("textarea")
            .press(key, None)
            .await?;
        for viewer in [wide, phone] {
            grid(viewer, stage, |cols, rows| (cols, rows) == phone_grid).await?;
        }
    }

    phone
        .set_viewport_size(Viewport {
            width: 360,
            height: 680,
        })
        .await?;
    let resized = grid(phone, "phone", |cols, rows| {
        cols < phone_grid.0 && rows < phone_grid.1
    })
    .await?;
    grid(wide, "phone", |cols, rows| (cols, rows) == resized).await?;
    for viewer in [wide, phone] {
        terminal::expect_output_contains(viewer, "image complete").await?;
        let text = terminal::rows(viewer)
            .text_content()
            .await?
            .unwrap_or_default();
        ensure!(
            !text.contains("/wAA"),
            "Kitty image bytes leaked into terminal output: {text}"
        );
        let picture = viewer
            .locator(handles::TERM_HOST)
            .locator("canvas.kitty-images");
        playwright_rs::expect(picture.clone())
            .to_be_visible()
            .await?;
        // Playwright exposes the canvas as an element, but reading its pixels needs the DOM API.
        let red: bool = picture.evaluate(
            r"canvas => {
                const data = canvas.getContext('2d').getImageData(0, 0, canvas.width, canvas.height).data;
                for (let i = 0; i < data.length; i += 4) {
                    if (data[i] === 255 && !data[i+1] && !data[i+2] && data[i+3] === 255) return true;
                }
                return false;
            }",
            None::<()>,
        ).await?;
        ensure!(
            red,
            "the split Kitty transmission did not paint its red image"
        );
    }
    phone.goto("about:blank", None).await?;
    grid(wide, "phone", |cols, rows| (cols, rows) == desktop_grid).await?;
    Ok(())
}

async fn grid(
    page: &Page,
    stage: &str,
    matches: impl Fn(usize, usize) -> bool,
) -> Result<(usize, usize)> {
    let deadline = Instant::now() + Duration::from_secs(12);
    let rows = terminal::rows(page);
    loop {
        let lines = rows.locator(":scope > div").all_text_contents().await?;
        if let Some(header) = lines.first()
            && let Some(size) = header.strip_prefix(stage)
            && let Some((cols, count)) = size.trim().split_once('x')
            && let (Ok(cols), Ok(count)) = (cols.parse(), count.trim().parse())
            && matches(cols, count)
            && lines.len() == count
            && lines.last().is_some_and(|line| line.ends_with("END"))
        {
            let host = page
                .locator(handles::TERM_HOST)
                .bounding_box()
                .await?
                .context("missing terminal viewport")?;
            let grid = rows.bounding_box().await?.context("missing visible grid")?;
            if grid.x + grid.width <= host.x + host.width + 1.0
                && grid.y + grid.height <= host.y + host.height + 1.0
            {
                return Ok((cols, count));
            }
        }
        if Instant::now() >= deadline {
            bail!(
                "expected the whole {stage} grid, saw {} rows from {:?} to {:?}",
                lines.len(),
                lines.first(),
                lines.last()
            );
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}
