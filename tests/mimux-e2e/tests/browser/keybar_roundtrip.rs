//! Keybar bytes reaching the hermetic echo PTY, and the bar docking above the
//! soft keyboard.

use std::time::Duration;

use anyhow::Result;
use mimux_e2e::{
    app::{self, ServerOptions},
    handles, poll, ws,
};
use playwright_rs::expect;

use crate::support::{Spec, assert_terminal_focused, filter_has_text, focus_terminal};

/// Storage key holding the user's configured keybar shortcuts.
const SHORTCUT_STORAGE_KEY: &str = "mimux.terminal.shortcuts";
/// Hides Esc and pins the order, so the bar renders a known key set.
const SHORTCUTS_WITHOUT_ESC: &str = "!esc,tab,ctrl,alt,interrupt,left,up,down,right,home,end";
/// The simulated iOS soft-keyboard height.
const KEYBOARD_HEIGHT_PX: u32 = 320;

/// Where the keybar and terminal tabs sit once the keyboard is open.
#[derive(Debug)]
struct KeyboardLayout {
    keyboard_top: f64,
    keybar_visible: bool,
    keybar_top: f64,
    keybar_bottom: f64,
    tabs_bottom: f64,
}

impl KeyboardLayout {
    /// The keybar docks to the top of the keyboard and sits below the tabs.
    fn is_docked(&self) -> bool {
        self.keybar_visible
            && (self.keybar_bottom - self.keyboard_top).abs() <= 4.0
            && self.tabs_bottom <= self.keybar_top + 0.5
    }
}

#[tokio::test]
async fn keybar_bytes_reach_the_echo_pty_and_dock_above_the_keyboard() -> Result<()> {
    let Some(spec) = Spec::start("keybar_roundtrip").await? else {
        return Ok(());
    };

    let outcome = async {
        let server = app::start(ServerOptions::default()).await?;
        let page = &spec.session.page;
        let sent = ws::capture(page).await?.sent;

        page.goto(&server.url("/?term=__mimux_echo__"), None)
            .await?;
        page.local_storage()
            .set_item(SHORTCUT_STORAGE_KEY, SHORTCUTS_WITHOUT_ESC)
            .await?;
        page.reload(None).await?;

        expect(page.locator(handles::TERM_HOST))
            .to_be_visible()
            .await?;
        expect(page.locator(handles::TERMINAL_SCREEN))
            .to_be_visible()
            .await?;

        assert_closed_chrome(page).await?;

        open_soft_keyboard(page).await?;
        assert_configured_keys_rendered(page).await?;

        // The initial resize frame confirms the terminal mounted and its input
        // channel is registered.
        poll::until_sync(
            "the PTY socket to send its initial resize frame",
            Duration::from_secs(8),
            || sent.text_contains("\"type\":\"resize\""),
        )
        .await?;

        focus_terminal(page).await?;

        // Tab is a configured shortcut, so it writes 0x09. Keybar presses must
        // leave focus on xterm's helper textarea, or the soft keyboard detaches
        // from the terminal.
        page.locator(handles::keybar_key("Tab")).click(None).await?;
        assert_terminal_focused(page, "Tab keybar press").await?;
        expect_byte(&sent, 0x09, "Tab").await?;

        // Sticky Ctrl arms the modifier, so the following typed 'l' writes 0x0c.
        page.locator(handles::keybar_key("Ctrl"))
            .click(None)
            .await?;
        assert_terminal_focused(page, "Ctrl keybar press").await?;
        page.keyboard().type_text("l", None).await?;
        expect_byte(&sent, 0x0c, "Ctrl+l").await?;

        page.keyboard().type_text("z", None).await?;
        expect(filter_has_text(&page.locator(handles::XTERM_ROWS), "z").first())
            .to_be_visible()
            .await?;

        page.locator(handles::keybar_key("Home"))
            .click(None)
            .await?;
        expect_sequence(&sent, b"\x1b[H", "Home").await?;
        page.locator(handles::keybar_key("End")).click(None).await?;
        expect_sequence(&sent, b"\x1b[F", "End").await?;

        // Keep ^C last: in the echo PTY it can terminate `cat` and close the
        // socket before any later byte assertion would run.
        page.locator(handles::keybar_key("^C")).click(None).await?;
        assert_terminal_focused(page, "^C keybar press").await?;
        expect_byte(&sent, 0x03, "^C").await?;
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}

/// Simulates the iOS `VisualViewport` keyboard offset and waits for the keybar
/// to settle against the keyboard's top edge.
///
/// The tabs share the screen's flex column with the terminal host, so both
/// shift up as the keyboard-open padding eases in; the settled layout is polled
/// rather than read mid-transition.
async fn open_soft_keyboard(page: &playwright_rs::protocol::Page) -> Result<()> {
    page.evaluate::<(), serde_json::Value>(
        &format!(
            "document.documentElement.style.setProperty('--kb', '{KEYBOARD_HEIGHT_PX}px');
             document.documentElement.dataset.keyboard = 'open';"
        ),
        None,
    )
    .await?;

    poll::until(
        "the keybar to dock at the top of the soft keyboard",
        Duration::from_secs(2),
        || async {
            let keybar = page.locator(handles::TERMINAL_KEYBAR);
            let tabs = page.locator(handles::TERMINAL_TABS);
            expect(keybar.clone()).to_be_visible().await?;
            let keybar_box = keybar
                .bounding_box()
                .await?
                .ok_or_else(|| anyhow::anyhow!("keybar has no layout box"))?;
            let tabs_box = tabs
                .bounding_box()
                .await?
                .ok_or_else(|| anyhow::anyhow!("terminal tabs have no layout box"))?;
            let layout = KeyboardLayout {
                keyboard_top: 844.0 - f64::from(KEYBOARD_HEIGHT_PX),
                keybar_visible: true,
                keybar_top: keybar_box.y,
                keybar_bottom: keybar_box.y + keybar_box.height,
                tabs_bottom: tabs_box.y + tabs_box.height,
            };
            Ok(layout.is_docked())
        },
    )
    .await
}

/// Asserts the shortcut settings drove the rendered key set: Esc hidden, the
/// configured keys present.
async fn assert_configured_keys_rendered(page: &playwright_rs::protocol::Page) -> Result<()> {
    let labels = page
        .locator(handles::KEYBAR_KEY)
        .all_text_contents()
        .await?;
    let trimmed: Vec<&str> = labels.iter().map(|label| label.trim()).collect();
    assert!(
        !trimmed.contains(&"Esc"),
        "Esc should be hidden: {trimmed:?}"
    );
    for expected in ["Tab", "Home", "End"] {
        assert!(
            trimmed.contains(&expected),
            "{expected} missing: {trimmed:?}"
        );
    }
    Ok(())
}

/// Asserts the chrome a live TUI shows before any soft keyboard appears.
async fn assert_closed_chrome(page: &playwright_rs::protocol::Page) -> Result<()> {
    // Closed chrome: a live TUI navigates through the top appbar, so the
    // bottom tabbar and the accessory keybar stay hidden until a soft
    // keyboard appears. The terminal quick-switch tabs stay visible between
    // the appbar and TUI viewport.
    let appbar = page
        .locator(handles::APPBAR)
        .bounding_box()
        .await?
        .ok_or_else(|| anyhow::anyhow!("application bar has no layout box"))?;
    let host = page
        .locator(handles::TERM_HOST)
        .bounding_box()
        .await?
        .ok_or_else(|| anyhow::anyhow!("terminal host has no layout box"))?;
    let tabs = page
        .locator(handles::TERMINAL_TABS)
        .bounding_box()
        .await?
        .ok_or_else(|| anyhow::anyhow!("terminal tabs have no layout box"))?;
    expect(page.locator(handles::TERMINAL_KEYBAR))
        .to_be_hidden()
        .await?;
    expect(page.locator(handles::TABBAR)).to_be_hidden().await?;
    expect(page.locator(handles::TERMINAL_TABS))
        .to_be_visible()
        .await?;
    anyhow::ensure!(
        tabs.y >= appbar.y + appbar.height - 0.5,
        "terminal tabs are above the application bar"
    );
    anyhow::ensure!(
        tabs.y + tabs.height <= host.y + 0.5,
        "terminal tabs overlap the terminal host"
    );
    anyhow::ensure!(
        appbar.y + appbar.height <= host.y + 0.5,
        "application bar is not before the terminal host"
    );
    Ok(())
}

async fn expect_byte(sent: &ws::Frames, byte: u8, label: &str) -> Result<()> {
    poll::until_sync(
        &format!("{label} to write {byte:#04x} to the PTY"),
        Duration::from_secs(3),
        || sent.contains_byte(byte),
    )
    .await
}

async fn expect_sequence(sent: &ws::Frames, needle: &[u8], label: &str) -> Result<()> {
    poll::until_sync(
        &format!("{label} to write {needle:?} to the PTY"),
        Duration::from_secs(3),
        || sent.contains_sequence(needle),
    )
    .await
}
