//! Sticky modifiers must survive repeated use.
//!
//! The reported phone regression: Ctrl armed and applied once then broke on
//! later taps, and Alt never applied at all. Both rounds are driven by touch,
//! not mouse, because that is how the failure was seen.

use std::time::Duration;

use anyhow::Result;
use mimux_e2e::{
    app::{self, ServerOptions},
    console, handles, poll, ws,
};
use playwright_rs::{expect, protocol::Page};

use crate::support::{Spec, assert_terminal_focused, expect_attached, focus_terminal};

/// Ctrl+l.
const CTRL_L: &[u8] = b"\x0c";
/// Ctrl+a.
const CTRL_A: &[u8] = b"\x01";
/// Alt+x, which the terminal sends as an ESC prefix.
const ALT_X: &[u8] = b"\x1bx";

/// The keybar key `label` while it is armed.
fn armed(label: &str) -> String {
    format!("{}.armed:has-text(\"{label}\")", handles::KEYBAR_KEY)
}

/// Brings up the keybar and focuses the terminal, which every round needs.
async fn open_keyboard_and_focus(page: &Page, traffic: &ws::Traffic) -> Result<()> {
    expect_attached(&page.locator(handles::KEYBAR)).await?;
    poll::until_sync(
        "the PTY socket to send its initial resize frame",
        Duration::from_secs(8),
        || traffic.sent.text_contains("\"type\":\"resize\""),
    )
    .await?;

    // Headless browsers have no IME, and the keybar is only visible and
    // tappable under `data-keyboard="open"`.
    page.evaluate::<(), serde_json::Value>(
        "document.documentElement.style.setProperty('--kb', '320px');
         document.documentElement.dataset.keyboard = 'open';",
        None,
    )
    .await?;
    expect(page.locator(handles::KEYBAR))
        .to_be_visible()
        .await?;
    focus_terminal(page).await
}

#[tokio::test]
async fn sticky_ctrl_and_alt_arm_apply_and_rearm_across_repeated_taps() -> Result<()> {
    let Some(spec) = Spec::start("keybar_sticky_modifiers").await? else {
        return Ok(());
    };

    let outcome = async {
        let server = app::start(ServerOptions::default()).await?;
        let page = &spec.session.page;
        let errors = console::capture_errors(page).await?;
        let traffic = ws::capture(page).await?;

        page.goto(&server.url("/?term=__mimux_echo__"), None)
            .await?;
        open_keyboard_and_focus(page, &traffic).await?;

        let ctrl = page.locator(handles::keybar_key("Ctrl"));
        let alt = page.locator(handles::keybar_key("Alt"));

        // Round 1: Ctrl arms, keeps focus, and rewrites the next key.
        ctrl.tap(None).await?;
        assert_terminal_focused(page, "Ctrl tap #1").await?;
        expect(page.locator(armed("Ctrl"))).to_be_visible().await?;
        page.keyboard().type_text("l", None).await?;
        expect_sequence(&traffic, CTRL_L, "Ctrl+l").await?;
        expect(page.locator(armed("Ctrl"))).to_have_count(0).await?;

        // Round 2 is the regression: a second Ctrl tap must arm again.
        ctrl.tap(None).await?;
        assert_terminal_focused(page, "Ctrl tap #2").await?;
        expect(page.locator(armed("Ctrl"))).to_be_visible().await?;
        page.keyboard().type_text("a", None).await?;
        expect_sequence(&traffic, CTRL_A, "Ctrl+a").await?;

        // Alt is the other half of the regression: it must arm and ESC-prefix.
        alt.tap(None).await?;
        assert_terminal_focused(page, "Alt tap").await?;
        expect(page.locator(armed("Alt"))).to_be_visible().await?;
        page.keyboard().type_text("x", None).await?;
        expect_sequence(&traffic, ALT_X, "Alt+x").await?;
        errors.assert_silent()
    }
    .await;

    spec.finish(outcome).await
}

#[tokio::test]
async fn sticky_modifiers_survive_ime_keystrokes() -> Result<()> {
    let Some(spec) = Spec::start("keybar_sticky_modifiers_ime").await? else {
        return Ok(());
    };

    let outcome = async {
        let server = app::start(ServerOptions::default()).await?;
        let page = &spec.session.page;
        let errors = console::capture_errors(page).await?;
        let traffic = ws::capture(page).await?;

        page.goto(&server.url("/?term=__mimux_echo__"), None)
            .await?;
        open_keyboard_and_focus(page, &traffic).await?;

        let ctrl = page.locator(handles::keybar_key("Ctrl"));
        let alt = page.locator(handles::keybar_key("Alt"));

        // The helper textarea must be reset after each keystroke, or the soft
        // keyboard keeps stale context for the next one.
        ctrl.tap(None).await?;
        type_through_ime(page, "l").await?;
        expect_sequence(&traffic, CTRL_L, "Ctrl+l through the IME").await?;
        expect_helper_textarea_cleared(page).await?;

        ctrl.tap(None).await?;
        type_through_ime(page, "a").await?;
        expect_sequence(&traffic, CTRL_A, "Ctrl+a through the IME").await?;
        expect_helper_textarea_cleared(page).await?;

        alt.tap(None).await?;
        type_through_ime(page, "x").await?;
        expect_sequence(&traffic, ALT_X, "Alt+x through the IME").await?;
        expect_helper_textarea_cleared(page).await?;
        errors.assert_silent()
    }
    .await;

    spec.finish(outcome).await
}

async fn expect_sequence(traffic: &ws::Traffic, needle: &[u8], label: &str) -> Result<()> {
    poll::until_sync(
        &format!("{label} to reach the PTY"),
        Duration::from_secs(3),
        || traffic.sent.contains_sequence(needle),
    )
    .await
}

async fn expect_helper_textarea_cleared(page: &Page) -> Result<()> {
    poll::until(
        "the helper textarea to be reset after the keystroke",
        Duration::from_secs(3),
        || async {
            let value: Option<String> = page
                .evaluate(
                    r"() => {
                        const textarea =
                            document.querySelector('.xterm-helper-textarea');
                        return textarea instanceof HTMLTextAreaElement
                            ? textarea.value : null;
                    }",
                    None::<&()>,
                )
                .await?;
            Ok(value.as_deref() == Some(""))
        },
    )
    .await
}

/// One GBoard-style keystroke: `keydown` with keyCode 229, then the IME mutates
/// the textarea and fires `input`. xterm emits the value diff through its
/// composition path rather than the keydown, which is the real Android path.
async fn type_through_ime(page: &Page, character: &str) -> Result<()> {
    page.evaluate::<&str, serde_json::Value>(
        r"(character) => {
            const textarea = document.querySelector('.xterm-helper-textarea');
            if (!(textarea instanceof HTMLTextAreaElement)) {
                throw new Error('xterm helper textarea missing');
            }
            const keydown = new KeyboardEvent('keydown', {
                bubbles: true, cancelable: true,
            });
            Object.defineProperty(keydown, 'keyCode', { get: () => 229 });
            Object.defineProperty(keydown, 'key', { get: () => 'Unidentified' });
            textarea.dispatchEvent(keydown);
            textarea.value += character;
            textarea.dispatchEvent(new InputEvent('input', {
                bubbles: true,
                composed: true,
                inputType: 'insertText',
                data: character,
            }));
        }",
        Some(&character),
    )
    .await?;
    // xterm emits the diff on a macrotask, so the assertion that follows polls.
    Ok(())
}
