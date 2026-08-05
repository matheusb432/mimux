//! Resume must keep terminal input working when its socket has gone stale.
//!
//! iOS can silently drop the PTY socket while this PWA is backgrounded, most
//! aggressively under Low Power Mode, without the page ever seeing a `close`
//! event: the event loop itself is suspended, so `readyState` stays frozen at
//! OPEN even though the connection is dead. Headless browsers have no real
//! "background the tab" primitive, so this synthesizes the DOM signals the
//! application listens to.

use std::time::Duration;

use anyhow::Result;
use mimux_e2e::{
    app::{self, ServerOptions},
    console, handles, poll, ws,
};
use playwright_rs::{expect, protocol::Page};

use crate::support::{Spec, attach_verdicts, filter_has_text, focus_terminal};

/// Drops outbound frames from the current socket while preserving its OPEN
/// state, then drives the browser lifecycle signal used for resume recovery.
const RECONNECT_HARNESS: &str = r"
    let currentSocket = null;
    const NativeWebSocket = window.WebSocket;
    window.WebSocket = new Proxy(NativeWebSocket, {
        construct(target, args) {
            const socket = new target(...args);
            currentSocket = socket;
            return socket;
        },
    });
    window.__makeCurrentSocketStale = () => {
        if (currentSocket === null) throw new Error('missing current WebSocket');
        Object.defineProperty(currentSocket, 'send', {
            configurable: true,
            value: () => {},
        });
    };
    let hidden = false;
    Object.defineProperty(document, 'hidden', {
        get: () => hidden, configurable: true,
    });
    Object.defineProperty(document, 'visibilityState', {
        get: () => (hidden ? 'hidden' : 'visible'), configurable: true,
    });
    window.__setHidden = (next) => {
        hidden = next;
        document.dispatchEvent(new Event('visibilitychange'));
    };
";

async fn set_hidden(page: &Page, hidden: bool) -> Result<()> {
    page.evaluate::<(), serde_json::Value>(&format!("window.__setHidden({hidden})"), None)
        .await?;
    Ok(())
}

async fn wait_for_connection(traffic: &ws::Traffic, expected_modes: usize) -> Result<()> {
    poll::until(
        "the terminal session to report its connection mode",
        Duration::from_secs(8),
        || async { Ok(attach_verdicts(&traffic.received).len() >= expected_modes) },
    )
    .await
}

async fn expect_terminal_echo(page: &Page, text: &str) -> Result<()> {
    focus_terminal(page).await?;
    page.keyboard().type_text(text, None).await?;
    expect(filter_has_text(&page.locator(handles::XTERM_ROWS), text).first())
        .to_be_visible()
        .await?;
    Ok(())
}

#[tokio::test]
async fn terminal_reconnects_on_resume_when_the_socket_is_stale() -> Result<()> {
    let Some(spec) = Spec::start("terminal_reconnect_on_resume").await? else {
        return Ok(());
    };

    let outcome = async {
        let server = app::start(ServerOptions::default()).await?;
        let page = &spec.session.page;
        let errors = console::capture_errors(page).await?;
        let traffic = ws::capture(page).await?;
        spec.session
            .context
            .add_init_script(RECONNECT_HARNESS)
            .await?;

        page.goto(&server.url("/?term=__mimux_echo__"), None)
            .await?;
        wait_for_connection(&traffic, 1).await?;
        expect_terminal_echo(page, "before-resume").await?;

        page.evaluate::<(), serde_json::Value>("window.__makeCurrentSocketStale()", None)
            .await?;
        set_hidden(page, true).await?;
        let modes_before_resume = attach_verdicts(&traffic.received).len();
        set_hidden(page, false).await?;

        wait_for_connection(&traffic, modes_before_resume + 1).await?;
        expect_terminal_echo(page, "after-resume").await?;
        errors.assert_silent()
    }
    .await;

    spec.finish(outcome).await
}
