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

// playwright-rs 0.15 has no WebKit clipboard setter, and paste is a retained user journey.
const WEBKIT_CLIPBOARD_READ_SCRIPT: &str = r"(text) => {
    Object.defineProperty(navigator, 'clipboard', {
        configurable: true,
        value: { readText: () => Promise.resolve(text) },
    });
}";

#[derive(Clone, Copy)]
pub enum TerminalSwipeDirection {
    Left,
    Right,
    Up,
    Down,
}

#[derive(Clone, Copy)]
struct TerminalPointerPosition {
    x: f64,
    y: f64,
}

#[derive(Clone, Copy)]
struct TerminalPointerSwipe {
    pointer_id: i32,
    primary: bool,
    start: TerminalPointerPosition,
    end: TerminalPointerPosition,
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

/// The group carrying the accessible name `name`.
#[must_use]
pub fn get_group(page: &Page, name: &str) -> Locator {
    page.get_by_role(AriaRole::Group, Some(named_exactly(name)))
}

/// The list carrying the accessible name `name`.
#[must_use]
pub fn get_list(page: &Page, name: &str) -> Locator {
    page.get_by_role(AriaRole::List, Some(named_exactly(name)))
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

/// Opens the terminal command palette from its floating action.
///
/// # Errors
///
/// Returns an error when the control cannot be tapped or the palette does not open.
pub async fn open_terminal_command_palette(page: &Page) -> Result<()> {
    let trigger = page.locator(mimux_e2e::handles::TERMINAL_COMMAND_PALETTE);
    trigger.tap(None).await?;
    expect(trigger).to_be_focused().await?;
    expect(get_button(page, "Select text"))
        .to_be_visible()
        .await?;
    Ok(())
}

/// Swipes across the middle of the active terminal host.
///
/// # Errors
///
/// Returns an error when the active host has no usable layout box or the browser rejects the touch
/// sequence.
pub async fn swipe_terminal(page: &Page, direction: TerminalSwipeDirection) -> Result<()> {
    swipe_terminal_with_pointer_count(page, direction, 1).await
}

/// Swipes two fingers together across the middle of the active terminal host.
///
/// # Errors
///
/// Returns an error when the active host has no usable layout box or the browser rejects the
/// pointer sequence.
pub async fn swipe_terminal_two_finger(
    page: &Page,
    direction: TerminalSwipeDirection,
) -> Result<()> {
    swipe_terminal_with_pointer_count(page, direction, 2).await
}

/// Taps the middle of the active terminal host with a touch pointer.
///
/// # Errors
///
/// Returns an error when the active host has no usable layout box or the browser rejects the
/// pointer sequence.
pub async fn tap_terminal(page: &Page) -> Result<()> {
    let terminal_host = page.locator(mimux_e2e::handles::TERM_HOST);
    let layout = terminal_host
        .bounding_box()
        .await?
        .context("active terminal host has no layout box")?;
    ensure!(
        layout.width > 0.0 && layout.height > 0.0,
        "active terminal host has zero-sized layout"
    );
    let position = TerminalPointerPosition {
        x: layout.x + layout.width * 0.5,
        y: layout.y + layout.height * 0.5,
    };
    dispatch_touch_pointer(&terminal_host, "pointerdown", 1, true, position, 1).await?;
    dispatch_touch_pointer(&terminal_host, "pointerup", 1, true, position, 0).await
}

async fn swipe_terminal_with_pointer_count(
    page: &Page,
    direction: TerminalSwipeDirection,
    pointer_count: usize,
) -> Result<()> {
    ensure!(
        matches!(pointer_count, 1 | 2),
        "terminal swipe supports one or two pointers"
    );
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
    let top_y = layout.y + layout.height * 0.2;
    let bottom_y = layout.y + layout.height * 0.8;
    let center_x = layout.x + layout.width * 0.5;
    let center_y = layout.y + layout.height * 0.5;
    let (start_x, end_x, start_y, end_y) = match direction {
        TerminalSwipeDirection::Left => (right_x, left_x, center_y, center_y),
        TerminalSwipeDirection::Right => (left_x, right_x, center_y, center_y),
        TerminalSwipeDirection::Up => (center_x, center_x, bottom_y, top_y),
        TerminalSwipeDirection::Down => (center_x, center_x, top_y, bottom_y),
    };
    let pointer_separation_px = 16.0;
    let pointers = (0..pointer_count)
        .map(|index| {
            let perpendicular_offset_px = if pointer_count == 1 {
                0.0
            } else if index == 0 {
                -pointer_separation_px
            } else {
                pointer_separation_px
            };
            let horizontal = matches!(
                direction,
                TerminalSwipeDirection::Left | TerminalSwipeDirection::Right
            );
            let (offset_x, offset_y) = if horizontal {
                (0.0, perpendicular_offset_px)
            } else {
                (perpendicular_offset_px, 0.0)
            };
            TerminalPointerSwipe {
                pointer_id: i32::try_from(index + 1).unwrap_or(i32::MAX),
                primary: index == 0,
                start: TerminalPointerPosition {
                    x: start_x + offset_x,
                    y: start_y + offset_y,
                },
                end: TerminalPointerPosition {
                    x: end_x + offset_x,
                    y: end_y + offset_y,
                },
            }
        })
        .collect::<Vec<_>>();
    for pointer in &pointers {
        dispatch_touch_pointer(
            &terminal_host,
            "pointerdown",
            pointer.pointer_id,
            pointer.primary,
            pointer.start,
            1,
        )
        .await?;
    }
    for pointer in &pointers {
        dispatch_touch_pointer(
            &terminal_host,
            "pointermove",
            pointer.pointer_id,
            pointer.primary,
            pointer.end,
            1,
        )
        .await?;
    }
    for pointer in &pointers {
        dispatch_touch_pointer(
            &terminal_host,
            "pointerup",
            pointer.pointer_id,
            pointer.primary,
            pointer.end,
            0,
        )
        .await?;
    }
    Ok(())
}

async fn dispatch_touch_pointer(
    target: &Locator,
    event_type: &str,
    pointer_id: i32,
    primary: bool,
    position: TerminalPointerPosition,
    buttons: i32,
) -> Result<()> {
    target
        .dispatch_event(
            event_type,
            Some(serde_json::json!({
                "bubbles": true,
                "cancelable": true,
                "pointerId": pointer_id,
                "isPrimary": primary,
                "button": 0,
                "buttons": buttons,
                "pointerType": "touch",
                "clientX": position.x,
                "clientY": position.y,
            })),
        )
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

fn named_exactly(name: &str) -> GetByRoleOptions {
    GetByRoleOptions::default().name(name).exact(true)
}

/// Waits for the active terminal to become interactive, then moves focus to xterm's helper
/// textarea, which owns terminal input.
///
/// # Errors
///
/// Returns an error when the terminal does not become interactive or the textarea refuses focus.
pub async fn focus_terminal(page: &Page) -> Result<()> {
    expect(page.locator(handles::TERMINAL_KEYBAR))
        .to_be_visible()
        .await?;
    let textarea = page.locator(handles::XTERM_HELPER_TEXTAREA);
    textarea.focus().await?;
    anyhow::ensure!(
        textarea.is_focused().await?,
        "xterm helper textarea could not be focused"
    );
    Ok(())
}

/// Waits for `session_name` to own input, then focuses its xterm textarea.
///
/// # Errors
///
/// Returns an error when the terminal does not become interactive or its textarea refuses focus.
pub async fn focus_terminal_session(page: &Page, session_name: &str) -> Result<()> {
    expect(page.locator(handles::TERMINAL_KEYBAR))
        .to_be_visible()
        .await?;
    let textarea = page.locator(handles::xterm_helper_textarea(session_name));
    textarea.focus().await?;
    anyhow::ensure!(
        textarea.is_focused().await?,
        "xterm helper textarea for {session_name:?} could not be focused"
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
