//! What every spec sets up and tears down.
//!
//! [`Spec`] bundles the two things each smoke needs around its assertions: a
//! skip when the built application is absent, and evidence that survives a
//! failure. Specs read as their assertions plus a `start` and a `finish`.

use std::path::PathBuf;

use anyhow::Result;
use mimux_e2e::{
    app,
    browser::{self, Session},
    evidence::Recording,
    poll,
    ws::Frames,
};
use playwright_rs::{
    expect,
    protocol::{
        AriaRole, FilterOptions, GetByRoleOptions, Locator, Page, WaitForOptions, WaitForState,
    },
};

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

    /// Opens a session without requiring the built application, for specs that
    /// serve their own content.
    ///
    /// # Errors
    ///
    /// Returns an error when the browser cannot be started.
    pub async fn start_without_app(name: &str) -> Result<Option<Self>> {
        let session = browser::open().await?;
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
    page.get_by_role(AriaRole::Dialog, None)
}

/// Opens the compact terminal action menu.
///
/// # Errors
///
/// Returns an error when the action control cannot be clicked or the menu
/// does not become visible.
pub async fn open_terminal_actions(page: &Page) -> Result<()> {
    page.locator(mimux_e2e::handles::TERMINAL_ACTIONS)
        .click(None)
        .await?;
    expect(page.locator(mimux_e2e::handles::TERMINAL_SELECT))
        .to_be_visible()
        .await?;
    Ok(())
}

/// Enters terminal text-selection mode through the action menu.
///
/// # Errors
///
/// Returns an error when the action menu or selection control cannot be used.
pub async fn enter_terminal_selection(page: &Page) -> Result<()> {
    open_terminal_actions(page).await?;
    page.locator(mimux_e2e::handles::TERMINAL_SELECT)
        .click(None)
        .await?;
    expect(page.locator(mimux_e2e::handles::TERMINAL_COPY_SELECTION))
        .to_be_visible()
        .await?;
    Ok(())
}

/// Opens the terminal command palette through the action menu.
///
/// # Errors
///
/// Returns an error when either control cannot be clicked.
pub async fn open_terminal_command_palette(page: &Page) -> Result<()> {
    open_terminal_actions(page).await?;
    get_button(page, "Command palette").click(None).await?;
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

/// The `attach` verdicts the server streamed over the PTY socket.
///
/// The server sends `{"type":"mode","attach":<bool>}` before any output,
/// telling the client whether closing the tab detaches a live session or kills
/// a shell. Waiting for the real verdict beats racing it.
#[must_use]
pub fn attach_verdicts(received: &Frames) -> Vec<bool> {
    received
        .text_frames()
        .iter()
        .filter_map(|frame| {
            let rest = frame.split_once(r#""type":"mode","attach":"#)?.1;
            if rest.starts_with("true") {
                Some(true)
            } else if rest.starts_with("false") {
                Some(false)
            } else {
                None
            }
        })
        .collect()
}

/// Polls until `locator` matches exactly `expected`, in order.
///
/// `to_have_text` compares one element against one string, so an ordered
/// multi-element assertion is polled here instead.
///
/// # Errors
///
/// Returns an error when the texts do not settle on `expected` in time.
pub async fn expect_texts(locator: &Locator, expected: &[&str]) -> Result<()> {
    let deadline = tokio::time::Instant::now() + poll::TIMEOUT;
    loop {
        let seen = locator.all_text_contents().await?;
        let trimmed: Vec<&str> = seen.iter().map(|text| text.trim()).collect();
        if trimmed == expected {
            return Ok(());
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(anyhow::anyhow!(
                "elements read {trimmed:?}, expected {expected:?}"
            ));
        }
        tokio::time::sleep(poll::INTERVAL).await;
    }
}

/// Waits until `locator` is present in the DOM, visible or not.
///
/// `playwright-rs` 0.15 has no `to_be_attached` assertion, and `to_be_visible`
/// is the wrong question for deliberately offscreen elements such as xterm's
/// helper textarea.
///
/// # Errors
///
/// Returns an error when the element does not attach in time.
pub async fn expect_attached(locator: &Locator) -> Result<()> {
    locator
        .wait_for(
            WaitForOptions::builder()
                .state(WaitForState::Attached)
                .build(),
        )
        .await
        .map_err(Into::into)
}

/// Focus state after an interaction, carrying enough context to say where
/// focus went instead.
#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct FocusState {
    ok: bool,
    active_tag: Option<String>,
    active_class: Option<String>,
}

/// Reads whether xterm's helper textarea currently holds focus.
const READ_FOCUS: &str = r"() => {
    const textarea = document.querySelector('.xterm-helper-textarea');
    const active = document.activeElement;
    return {
        ok: textarea !== null && active === textarea,
        activeTag: active?.tagName ?? null,
        activeClass: active?.className ?? null,
    };
}";

/// Moves focus to xterm's helper textarea, which owns terminal input.
///
/// # Errors
///
/// Returns an error when the textarea is missing or refuses focus.
pub async fn focus_terminal(page: &Page) -> Result<()> {
    let focused: bool = page
        .evaluate(
            r"() => {
                const textarea = document.querySelector('.xterm-helper-textarea');
                if (!(textarea instanceof HTMLElement)) return false;
                textarea.focus();
                return document.activeElement === textarea;
            }",
            None::<&()>,
        )
        .await?;
    if !focused {
        return Err(anyhow::anyhow!(
            "xterm helper textarea could not be focused"
        ));
    }
    Ok(())
}

/// Asserts focus is still on the terminal after `label`.
///
/// Keybar presses must never steal focus, or the soft keyboard detaches from
/// the terminal on a phone.
///
/// # Errors
///
/// Returns an error naming the element that took focus instead.
pub async fn assert_terminal_focused(page: &Page, label: &str) -> Result<()> {
    let state: FocusState = page.evaluate(READ_FOCUS, None::<&()>).await?;
    if !state.ok {
        return Err(anyhow::anyhow!(
            "{label} moved focus away from xterm: tag={:?} class={:?}",
            state.active_tag,
            state.active_class
        ));
    }
    Ok(())
}

/// Reads `attribute` from every element `locator` matches, in document order.
///
/// # Errors
///
/// Returns an error when the page rejects the evaluation.
pub async fn attribute_values(locator: &Locator, attribute: &str) -> Result<Vec<String>> {
    locator
        .evaluate_all::<Vec<String>, _>(
            "(elements, attribute) => elements.map((e) => e.getAttribute(attribute) ?? '')",
            Some(attribute),
        )
        .await
        .map_err(Into::into)
}
