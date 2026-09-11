//! Terminal observations through xterm's public API and native editing-event fixtures.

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
    const logicalLines = [];
    for (let index = 0; index < buffer.length; index += 1) {
        const line = buffer.getLine(index);
        lines.push(line?.translateToString(true).replaceAll('\u00a0', ' ') ?? '');
        const fragment = line?.translateToString(!buffer.getLine(index + 1)?.isWrapped).replaceAll('\u00a0', ' ') ?? '';
        if (line?.isWrapped && logicalLines.length > 0) {
            logicalLines[logicalLines.length - 1] += fragment;
        } else {
            logicalLines.push(fragment);
        }
    }
    const cursorLine = buffer.getLine(buffer.baseY + buffer.cursorY);
    return {
        columns: terminal.cols,
        rows: terminal.rows,
        viewport_y: buffer.viewportY,
        smooth_scroll_duration_milliseconds: terminal.options.smoothScrollDuration,
        cursor_line: cursorLine?.translateToString(true).replaceAll('\u00a0', ' ') ?? '',
        lines,
        logical_lines: logicalLines,
    };
}";

// playwright-rs has no input-only deletion or same-task IME edit binding; both can lose Backspace.
const BACKWARD_DELETION_SCRIPT: &str = r"(textarea, imeKey) => {
    if (imeKey) textarea.dispatchEvent(new KeyboardEvent('keydown', { key: 'Unidentified', keyCode: 229, bubbles: true }));
    const options = { inputType: 'deleteContentBackward', bubbles: true };
    if (!textarea.dispatchEvent(new InputEvent('beforeinput', { ...options, cancelable: true }))) return;
    textarea.setRangeText('', Math.max(0, textarea.selectionStart - 1), textarea.selectionEnd, 'end');
    textarea.dispatchEvent(new InputEvent('input', options));
    if (imeKey) textarea.dispatchEvent(new KeyboardEvent('keyup', { key: 'Unidentified', keyCode: 229, bubbles: true }));
}";

// playwright-rs has no composition API; this protects text from composing deletions and deferred
// resets.
const COMPOSITION_DELETION_SCRIPT: &str = r"(textarea, committed) => {
    const start = textarea.selectionStart;
    textarea.dispatchEvent(new CompositionEvent('compositionstart', { bubbles: true }));
    textarea.dispatchEvent(new CompositionEvent('compositionupdate', { data: committed + 'x', bubbles: true }));
    textarea.setRangeText(committed + 'x', start, textarea.selectionEnd, 'end');
    textarea.dispatchEvent(new InputEvent('input', { inputType: 'insertCompositionText', data: committed + 'x', isComposing: true, bubbles: true }));
    textarea.dispatchEvent(new InputEvent('beforeinput', { inputType: 'deleteContentBackward', isComposing: true, bubbles: true }));
    textarea.setRangeText('', textarea.selectionEnd - 1, textarea.selectionEnd, 'end');
    textarea.dispatchEvent(new InputEvent('input', { inputType: 'deleteContentBackward', isComposing: true, bubbles: true }));
    textarea.dispatchEvent(new CompositionEvent('compositionupdate', { data: committed, bubbles: true }));
    textarea.dispatchEvent(new CompositionEvent('compositionend', { data: committed, bubbles: true }));
    return new Promise(resolve => setTimeout(resolve, 0));
}";

/// Delivers a browser deletion without keyboard events, independently of native hold generation.
///
/// # Errors
///
/// Returns an error when the terminal input surface is unavailable or evaluation fails.
pub async fn delete_backward_without_key_event(page: &Page) -> Result<()> {
    page.locator(handles::XTERM_HELPER_TEXTAREA)
        .evaluate::<(), bool>(BACKWARD_DELETION_SCRIPT, Some(false))
        .await?;
    Ok(())
}

/// Delivers the unidentified-key and deletion sequence used by software IMEs.
///
/// # Errors
///
/// Returns an error when the terminal input surface is unavailable or evaluation fails.
pub async fn delete_backward_with_ime_key_event(page: &Page) -> Result<()> {
    page.locator(handles::XTERM_HELPER_TEXTAREA)
        .evaluate::<(), bool>(BACKWARD_DELETION_SCRIPT, Some(true))
        .await?;
    Ok(())
}

/// Composes text, deletes a composing character, then commits the remaining text.
///
/// An empty `committed` string exercises composition cancellation.
///
/// # Errors
///
/// Returns an error when the terminal input surface is unavailable or evaluation fails.
pub async fn compose_with_backspace(page: &Page, committed: &str) -> Result<()> {
    page.locator(handles::XTERM_HELPER_TEXTAREA)
        .evaluate::<(), &str>(COMPOSITION_DELETION_SCRIPT, Some(committed))
        .await?;
    Ok(())
}

/// Public xterm state exposed by the active terminal host.
#[derive(Debug, Deserialize)]
pub struct Snapshot {
    pub columns: u32,
    pub rows: u32,
    pub viewport_y: u32,
    pub smooth_scroll_duration_milliseconds: u16,
    pub cursor_line: String,
    pub lines: Vec<String>,
    pub logical_lines: Vec<String>,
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

/// Waits until an active-buffer logical line contains `expected`, including soft wraps.
///
/// # Errors
///
/// Returns an error when the xterm buffer cannot be read or never contains the text.
pub async fn expect_buffer_contains(page: &Page, expected: &str) -> Result<()> {
    poll::until(
        &format!("the active xterm buffer to contain {expected:?}"),
        poll::TIMEOUT,
        || async {
            Ok(try_snapshot(page).await?.is_some_and(|snapshot| {
                snapshot
                    .logical_lines
                    .iter()
                    .any(|line| line.contains(expected))
            }))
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
