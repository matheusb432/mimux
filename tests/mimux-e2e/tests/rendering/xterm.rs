//! Public xterm buffer state for renderer contracts only.

use anyhow::{Context as _, Result};
use mimux_e2e::handles;
use playwright_rs::Page;
use serde::Deserialize;

// playwright-rs has no xterm parser/buffer binding. These renderer contracts must also
// detect obsolete or duplicated output outside the visible rows after a resize or resume.
const SNAPSHOT: &str = r"(host) => {
    const terminal = host.__mimuxTerminal;
    if (!terminal) return null;
    const buffer = terminal.buffer.active;
    return {
        columns: terminal.cols,
        rows: terminal.rows,
        lines: Array.from({ length: Math.min(buffer.length, 1000) }, (_, index) =>
            buffer.getLine(index)?.translateToString(true) ?? ''),
    };
}";

#[derive(Deserialize, Debug)]
pub(super) struct Snapshot {
    pub columns: u32,
    pub rows: u32,
    pub lines: Vec<String>,
}

pub(super) async fn snapshot(page: &Page) -> Result<Snapshot> {
    let snapshot: Option<Snapshot> = page
        .locator(handles::TERM_HOST)
        .evaluate(SNAPSHOT, None::<()>)
        .await?;
    snapshot.context("the active terminal did not expose its xterm instance")
}
