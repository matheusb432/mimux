//! Browser journey setup, interaction helpers, and evidence capture.

use std::path::PathBuf;

use anyhow::{Context as _, Result, ensure};
use mimux_e2e::{
    app,
    browser::{self, Session},
    evidence::Recording,
    handles,
};
use playwright_rs::{
    expect,
    protocol::{AriaRole, FilterOptions, GetByRoleOptions, Locator, Page},
};
use serde::Serialize;

// playwright-rs 0.15 has no WebKit clipboard setter, and paste is a retained user journey.
const WEBKIT_CLIPBOARD_READ_SCRIPT: &str = r"(text) => {
    Object.defineProperty(navigator, 'clipboard', {
        configurable: true,
        value: { readText: () => Promise.resolve(text) },
    });
}";

// playwright-rs 0.15 exposes touch taps but no touch move sequence, and terminal swiping is a
// retained user journey. Locator evaluation keeps the synthetic event scoped to the real host.
const TOUCH_SWIPE_SCRIPT: &str = r"(target, gesture) => {
    const makeTouch = (identifier, clientX, clientY) => {
        try {
            return new Touch({ identifier, target, clientX, clientY });
        } catch {
            return document.createTouch(
                window, target, identifier, clientX, clientY, clientX, clientY);
        }
    };
    const makeList = (touches) =>
        typeof document.createTouchList === 'function'
            ? document.createTouchList(...touches)
            : touches;
    const dispatch = (type, touches, changedTouches) => target.dispatchEvent(new TouchEvent(type, {
        bubbles: true,
        cancelable: true,
        touches: makeList(touches),
        targetTouches: makeList(touches),
        changedTouches: makeList(changedTouches),
    }));
    const start = makeTouch(1, gesture.start_x, gesture.y);
    const end = makeTouch(1, gesture.end_x, gesture.y);
    dispatch('touchstart', [start], [start]);
    dispatch('touchmove', [end], [end]);
    dispatch('touchend', [], [end]);
    return true;
}";

#[derive(Clone, Copy)]
pub enum HorizontalSwipeDirection {
    Left,
    Right,
}

#[derive(Serialize)]
struct HorizontalSwipeCoordinates {
    start_x: f64,
    end_x: f64,
    y: f64,
}

/// A running spec: its browser session and its evidence recorder.
pub struct Spec {
    /// The isolated context and page this spec drives.
    pub session: Session,
    recording: Recording,
}

impl Spec {
    /// Opens a session for `name`, or returns `None` when the built
    /// application is missing so the spec can return early.
    ///
    /// # Errors
    ///
    /// Returns an error when the browser cannot be started.
    pub async fn start(name: &str) -> Result<Option<Self>> {
        Self::start_with(name, |options| options).await
    }

    /// Opens a configured session for `name`, or returns `None` when the built
    /// application is absent.
    ///
    /// # Errors
    ///
    /// Returns an error when the browser cannot be started.
    pub async fn start_with<F>(name: &str, configure: F) -> Result<Option<Self>>
    where
        F: FnOnce(
            playwright_rs::protocol::BrowserContextOptionsBuilder,
        ) -> playwright_rs::protocol::BrowserContextOptionsBuilder,
    {
        if let Some(reason) = app::built_app_missing_reason() {
            eprintln!("skipping {name}: {reason}");
            return Ok(None);
        }
        let session = browser::open_with(configure).await?;
        let recording = Recording::new(&session, name);
        Ok(Some(Self { session, recording }))
    }

    /// Writes the spec's evidence according to `outcome` and returns it.
    ///
    /// Call this instead of propagating with `?` from the spec body, so a
    /// failure still leaves evidence behind.
    ///
    /// # Errors
    ///
    /// Returns `outcome`'s error, or an evidence-writing error when `outcome`
    /// is `Ok`.
    pub async fn finish(self, outcome: Result<()>) -> Result<()> {
        let saved = self.recording.finish(outcome.is_ok()).await;
        let _ = self.session.context.close().await;
        match (outcome, saved) {
            (Err(failure), Ok(written)) if !written.is_empty() => {
                Err(failure.context(format!("evidence saved to {}", join_paths(&written))))
            }
            (Err(failure), _) => Err(failure),
            (Ok(()), Ok(_)) => Ok(()),
            (Ok(()), Err(evidence_failure)) => Err(evidence_failure),
        }
    }
}

/// Renders written evidence paths as one comma-separated line.
fn join_paths(paths: &[PathBuf]) -> String {
    paths
        .iter()
        .map(|path| path.display().to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

/// Narrows `locator` to elements containing `text`.
#[must_use]
pub fn filter_has_text(locator: &Locator, text: &str) -> Locator {
    locator.filter(FilterOptions::default().has_text(text))
}

/// The button carrying the accessible name `name`.
#[must_use]
pub fn get_button(page: &Page, name: &str) -> Locator {
    page.get_by_role(AriaRole::Button, Some(named_exactly(name)))
}

/// The button carrying the accessible name `name`, searched only inside
/// `scope`.
#[must_use]
pub fn get_button_within(scope: &Locator, name: &str) -> Locator {
    scope.get_by_role(AriaRole::Button, Some(named_exactly(name)))
}

/// The page's dialog, wherever it portals to.
#[must_use]
pub fn dialog(page: &Page) -> Locator {
    page.locator(handles::ANY_DIALOG)
}

/// Enters terminal text-selection mode through the command palette.
///
/// # Errors
///
/// Returns an error when the command palette or selection control cannot be used.
pub async fn enter_terminal_selection(page: &Page) -> Result<()> {
    open_terminal_command_palette(page).await?;
    page.locator(mimux_e2e::handles::TERMINAL_SELECT)
        .tap(None)
        .await?;
    expect(page.locator(mimux_e2e::handles::TERMINAL_COPY_SELECTION))
        .to_be_visible()
        .await?;
    Ok(())
}

/// Opens the terminal command palette from its floating action.
///
/// # Errors
///
/// Returns an error when the control cannot be tapped or the palette does not open.
pub async fn open_terminal_command_palette(page: &Page) -> Result<()> {
    page.locator(mimux_e2e::handles::TERMINAL_COMMAND_PALETTE)
        .tap(None)
        .await?;
    expect(dialog(page)).to_be_visible().await?;
    expect(page.locator(mimux_e2e::handles::TERMINAL_COMMAND_PALETTE_QUERY))
        .to_be_focused()
        .await?;
    Ok(())
}

/// Swipes horizontally across the active terminal host.
///
/// # Errors
///
/// Returns an error when the active host has no usable layout box or the browser rejects the touch
/// sequence.
pub async fn swipe_terminal(page: &Page, direction: HorizontalSwipeDirection) -> Result<()> {
    let terminal_host = page.locator(mimux_e2e::handles::TERM_HOST);
    let layout = terminal_host
        .bounding_box()
        .await?
        .context("active terminal host has no layout box")?;
    ensure!(
        layout.width > 0.0 && layout.height > 0.0,
        "active terminal host has zero-sized layout"
    );
    let left_x = layout.x + layout.width * 0.2;
    let right_x = layout.x + layout.width * 0.8;
    let (start_x, end_x) = match direction {
        HorizontalSwipeDirection::Left => (right_x, left_x),
        HorizontalSwipeDirection::Right => (left_x, right_x),
    };
    let coordinates = HorizontalSwipeCoordinates {
        start_x,
        end_x,
        y: layout.y + layout.height * 0.5,
    };
    let _: bool = terminal_host
        .evaluate(TOUCH_SWIPE_SCRIPT, Some(coordinates))
        .await?;
    Ok(())
}

/// Seeds the next clipboard read through browser state supported by the active engine.
///
/// Chromium receives a real keyboard copy. `WebKit` needs a scoped read shim because
/// `playwright-rs` exposes no clipboard setter for that engine.
///
/// # Errors
///
/// Returns an error when the active engine cannot seed the clipboard or restore the application
/// page.
pub async fn seed_clipboard(page: &Page, text: &str) -> Result<()> {
    let engine = browser::Engine::from_env();
    if engine == browser::Engine::Webkit {
        page.evaluate::<String, serde_json::Value>(
            WEBKIT_CLIPBOARD_READ_SCRIPT,
            Some(&text.to_owned()),
        )
        .await?;
        return Ok(());
    }
    let context = page.context()?;
    context
        .grant_permissions(&["clipboard-read", "clipboard-write"], None)
        .await?;

    let clipboard_page = context.new_page().await?;
    let seed_result = async {
        clipboard_page
            .set_content(r#"<textarea aria-label="Clipboard seed"></textarea>"#, None)
            .await?;
        let seed =
            clipboard_page.get_by_role(AriaRole::Textbox, Some(named_exactly("Clipboard seed")));
        seed.fill(text, None).await?;
        seed.focus().await?;
        seed.press("Control+A", None).await?;
        seed.press("Control+C", None).await?;
        Ok::<(), anyhow::Error>(())
    }
    .await;
    let close_result = clipboard_page.close().await;

    seed_result?;
    close_result?;
    page.bring_to_front().await?;
    Ok(())
}

/// The button whose accessible name merely contains `text`, searched inside
/// `scope`. Use when the full name carries variable trailing detail.
#[must_use]
pub fn get_button_containing_within(scope: &Locator, text: &str) -> Locator {
    scope.get_by_role(
        AriaRole::Button,
        Some(GetByRoleOptions::default().name(text)),
    )
}

fn named_exactly(name: &str) -> GetByRoleOptions {
    GetByRoleOptions::default().name(name).exact(true)
}

/// Moves focus to xterm's helper textarea, which owns terminal input.
///
/// # Errors
///
/// Returns an error when the textarea is missing or refuses focus.
pub async fn focus_terminal(page: &Page) -> Result<()> {
    let textarea = page.locator(handles::XTERM_HELPER_TEXTAREA);
    textarea.focus().await?;
    anyhow::ensure!(
        textarea.is_focused().await?,
        "xterm helper textarea could not be focused"
    );
    Ok(())
}

/// Reads `attribute` from every element `locator` matches, in document order.
///
/// # Errors
///
/// Returns an error when the locator lookup or attribute read fails.
pub async fn attribute_values(locator: &Locator, attribute: &str) -> Result<Vec<String>> {
    let mut values = Vec::new();
    for element in locator.all().await? {
        values.push(element.get_attribute(attribute).await?.unwrap_or_default());
    }
    Ok(values)
}
