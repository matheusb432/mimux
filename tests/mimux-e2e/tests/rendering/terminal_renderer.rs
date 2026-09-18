//! Xterm write completion, fit scheduling, and stream replacement contracts.

use std::path::Path;

use anyhow::{Result, ensure};
use mimux_e2e::{
    app::{ProfileFileFilterSeed, ServerOptions, TrackedProjectSeed},
    console, handles,
    spec::Spec,
    terminal,
};
use playwright_rs::expect;

// playwright-rs has no xterm parser binding; pausing a public async OSC handler makes the
// output/resize race deterministic without replacing the socket or renderer.
const TERMINAL_OUTPUT_PAUSE: &str = r"(host, action) => {
    if (action === 'install') {
        let entered;
        const ready = new Promise(resolve => { entered = resolve; });
        let release;
        const gate = new Promise(resolve => { release = resolve; });
        const timeout = setTimeout(() => release(false), 5000);
        const handler = host.__mimuxTerminal.parser.registerOscHandler(777, () => {
            entered();
            return gate;
        });
        host.__outputPause = { ready, release: () => {
            clearTimeout(timeout);
            handler.dispose();
            release(true);
        }};
    } else if (action === 'wait') {
        return Promise.race([
            host.__outputPause.ready,
            new Promise((_, reject) => setTimeout(() => reject(new Error('output did not arrive')), 5000))
        ]);
    } else if (action === 'resume') {
        window.dispatchEvent(new PageTransitionEvent('pageshow', { persisted: true }));
    } else {
        host.__outputPause.release();
        delete host.__outputPause;
    }
}";

fn terminal_output_fixture(workspace: &Path) -> Result<(ServerOptions, std::path::PathBuf)> {
    let options = ServerOptions::tracked_profile(
        "work",
        vec![TrackedProjectSeed::new(workspace, "PWF", "pwf", "pwf")],
        ProfileFileFilterSeed::ProfileProjects,
    )?;
    let fixture = options
        .multiplexer
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("terminal fixture is missing"))?
        .directory
        .path();
    let executable = fixture.join("tmux");
    let output = fixture.join("terminal-output");
    std::fs::write(&output, "")?;
    let script = std::fs::read_to_string(&executable)?;
    std::fs::write(
        &executable,
        script.replace("exec cat", "exec tail -c +1 -f \"$root/terminal-output\""),
    )?;
    Ok((options, output))
}

#[tokio::test]
async fn queued_terminal_progress_does_not_duplicate_when_the_viewport_resizes() -> Result<()> {
    let workspace = tempfile::tempdir()?;
    let (options, output) = terminal_output_fixture(workspace.path())?;
    let spec = Spec::start("terminal-output-resize", options).await?;
    let outcome = async {
        let server = &spec.server;
        let page = &spec.session.page;
        let errors = console::capture_errors(page).await?;
        page.set_viewport_size(playwright_rs::protocol::Viewport {
            width: 900,
            height: 844,
        })
        .await?;
        server.authorize(page).await?;
        page.goto(&server.url("/terminal?term=pwf"), None).await?;
        expect(page.locator(handles::TERM_HOST))
            .to_be_visible()
            .await?;
        expect(page.locator(handles::XTERM_HELPER_TEXTAREA))
            .to_have_count(1)
            .await?;
        let host = page.locator(handles::TERM_HOST);
        host.evaluate::<(), _>(TERMINAL_OUTPUT_PAUSE, Some("install"))
            .await?;
        let progress = "\rCompiling pwf-client v0.1.0 /workspace/pwf-client\x1b[K".repeat(20);
        std::fs::write(
            &output,
            format!("\x1b[2J\x1b[H\x1b]777;pause\x07{progress}"),
        )?;
        host.evaluate::<(), _>(TERMINAL_OUTPUT_PAUSE, Some("wait"))
            .await?;
        page.set_viewport_size(playwright_rs::protocol::Viewport {
            width: 260,
            height: 844,
        })
        .await?;
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        host.evaluate::<(), _>(TERMINAL_OUTPUT_PAUSE, Some("release"))
            .await?;
        terminal::expect_output_contains(page, "Compiling").await?;
        let snapshot = crate::xterm::snapshot(page).await?;
        ensure!(
            snapshot
                .lines
                .iter()
                .filter(|line| line.contains("Compiling"))
                .count()
                == 1,
            "a single updating progress line was duplicated: {:?}",
            snapshot.lines
        );
        errors.assert_silent()
    }
    .await;
    spec.finish(outcome).await
}

#[tokio::test]
async fn terminal_resume_discards_pending_output_and_layout_from_the_previous_stream() -> Result<()>
{
    let workspace = tempfile::tempdir()?;
    let (options, output) = terminal_output_fixture(workspace.path())?;
    let spec = Spec::start("terminal-resume-pending-output", options).await?;
    let outcome = async {
        let server = &spec.server;
        let page = &spec.session.page;
        let errors = console::capture_errors(page).await?;
        server.authorize(page).await?;
        page.goto(&server.url("/terminal?term=pwf"), None).await?;
        expect(page.locator(handles::XTERM_HELPER_TEXTAREA))
            .to_have_count(1)
            .await?;
        let host = page.locator(handles::TERM_HOST);
        host.evaluate::<(), _>(TERMINAL_OUTPUT_PAUSE, Some("install"))
            .await?;
        std::fs::write(&output, "\x1b]777;pause\x07obsolete-output")?;
        host.evaluate::<(), _>(TERMINAL_OUTPUT_PAUSE, Some("wait"))
            .await?;
        page.set_viewport_size(playwright_rs::protocol::Viewport {
            width: 260,
            height: 600,
        })
        .await?;
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        std::fs::write(&output, "\x1b[2J\x1b[Hresumed-clean")?;
        host.evaluate::<(), _>(TERMINAL_OUTPUT_PAUSE, Some("resume"))
            .await?;
        terminal::expect_output_contains(page, "resumed-clean").await?;
        host.evaluate::<(), _>(TERMINAL_OUTPUT_PAUSE, Some("release"))
            .await?;
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        let snapshot = crate::xterm::snapshot(page).await?;
        ensure!(
            !snapshot
                .lines
                .iter()
                .any(|line| line.contains("obsolete-output")),
            "output from the previous stream appeared after resume"
        );
        terminal::expect_output_contains(page, "resumed-clean").await?;
        errors.assert_silent()
    }
    .await;
    spec.finish(outcome).await
}
