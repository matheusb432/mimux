//! Stable observations of the active xterm instance through its public API.

use anyhow::{Context as _, Result};
use playwright_rs::protocol::Page;
use serde::Deserialize;

use crate::{handles, poll};

// Playwright cannot read canvas-rendered xterm cells; retained journeys need public buffer state.
const SNAPSHOT_SCRIPT: &str = r"(host) => {
    const terminal = host.__mimuxTerminal;
    if (!terminal) return null;

    const buffer = terminal.buffer.active;
    const lines = [];
    for (let index = 0; index < buffer.length; index += 1) {
        lines.push(buffer.getLine(index)?.translateToString(true).replaceAll('\u00a0', ' ') ?? '');
    }
    const cursorLine = buffer.getLine(buffer.baseY + buffer.cursorY);
    return {
        columns: terminal.cols,
        rows: terminal.rows,
        viewport_y: buffer.viewportY,
        smooth_scroll_duration_milliseconds: terminal.options.smoothScrollDuration,
        cursor_line: cursorLine?.translateToString(true).replaceAll('\u00a0', ' ') ?? '',
        lines,
    };
}";

/// Public xterm state exposed by the active terminal host.
#[derive(Debug, Deserialize)]
pub struct Snapshot {
    pub columns: u32,
    pub rows: u32,
    pub viewport_y: u32,
    pub smooth_scroll_duration_milliseconds: u16,
    pub cursor_line: String,
    pub lines: Vec<String>,
}

/// Reads the active terminal through xterm's public dimensions and buffer APIs.
///
/// # Errors
///
/// Returns an error when the page evaluation fails or no terminal is mounted.
pub async fn snapshot(page: &Page) -> Result<Snapshot> {
    try_snapshot(page)
        .await?
        .context("the active terminal did not expose its xterm instance")
}

/// Waits until an active-buffer line contains `expected`.
///
/// # Errors
///
/// Returns an error when the xterm buffer cannot be read or never contains the text.
pub async fn expect_buffer_contains(page: &Page, expected: &str) -> Result<()> {
    poll::until(
        &format!("the active xterm buffer to contain {expected:?}"),
        poll::TIMEOUT,
        || async {
            Ok(try_snapshot(page)
                .await?
                .is_some_and(|snapshot| snapshot.lines.iter().any(|line| line.contains(expected))))
        },
    )
    .await
}

async fn try_snapshot(page: &Page) -> Result<Option<Snapshot>> {
    let host = page.locator(handles::TERM_HOST);
    if host.count().await? != 1 {
        return Ok(None);
    }
    Ok(host.evaluate(SNAPSHOT_SCRIPT, None::<()>).await?)
}
