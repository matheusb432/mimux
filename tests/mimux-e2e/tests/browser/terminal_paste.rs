//! User-activated command-palette paste through the served terminal and echo PTY.

use std::time::Duration;

use anyhow::Result;
use mimux_e2e::{
    app::{self, ServerOptions},
    console, handles, poll, ws,
};
use playwright_rs::{expect, protocol::Page};

use crate::support::{
    Spec, assert_terminal_focused, dialog, filter_has_text, get_button,
    open_terminal_command_palette,
};

const NO_INPUT_WINDOW: Duration = Duration::from_millis(400);
const CLIPBOARD_LINE_FIRST: &str = "paste-alpha";
const CLIPBOARD_LINE_SECOND: &str = "paste-beta";

const RECORD_CLIPBOARD_READ: &str = r"
    window.__clipboardReads = 0;
    window.__clipboardReadUserActivated = false;
    Object.defineProperty(navigator, 'clipboard', {
        configurable: true,
        value: {
            readText: () => {
                window.__clipboardReads += 1;
                window.__clipboardReadUserActivated =
                    navigator.userActivation?.isActive === true
                    || window.event?.isTrusted === true;
                return Promise.resolve('paste-alpha\npaste-beta');
            },
        },
    });
";

const REJECT_CLIPBOARD_READ: &str = r"
    window.__clipboardReads = 0;
    Object.defineProperty(navigator, 'clipboard', {
        configurable: true,
        value: {
            readText: () => {
                window.__clipboardReads += 1;
                return Promise.reject(new Error('injected clipboard rejection'));
            },
        },
    });
";

#[tokio::test]
async fn command_palette_paste_reaches_the_echo_pty_from_the_activating_tap() -> Result<()> {
    let Some(spec) = Spec::start("terminal_paste_success").await? else {
        return Ok(());
    };

    let outcome = async {
        spec.session
            .context
            .add_init_script(RECORD_CLIPBOARD_READ)
            .await?;
        let server = app::start(ServerOptions::default()).await?;
        let page = &spec.session.page;
        let errors = console::capture_errors(page).await?;
        let sent = ws::capture(page).await?.sent;
        open_echo(page, &server, &sent).await?;
        sent.clear();

        open_terminal_command_palette(page).await?;
        assert_eq!(clipboard_read_count(page).await?, 0);
        get_button(page, "Paste clipboard").tap(None).await?;

        poll::until_sync(
            "the clipboard text to reach the PTY socket",
            Duration::from_secs(5),
            || {
                sent.contains_sequence(CLIPBOARD_LINE_FIRST.as_bytes())
                    && sent.contains_sequence(CLIPBOARD_LINE_SECOND.as_bytes())
            },
        )
        .await?;
        assert_eq!(clipboard_read_count(page).await?, 1);
        assert!(
            page.evaluate::<(), bool>("window.__clipboardReadUserActivated", None)
                .await?,
            "clipboard read was deferred past the activating tap"
        );
        expect(dialog(page)).to_have_count(0).await?;
        expect(filter_has_text(&page.locator(handles::XTERM_ROWS), CLIPBOARD_LINE_SECOND).first())
            .to_be_visible()
            .await?;
        assert_terminal_focused(page, "command palette terminal paste").await?;
        errors.assert_silent()
    }
    .await;

    spec.finish(outcome).await
}

#[tokio::test]
async fn rejected_command_palette_paste_reports_recovery_without_pty_input() -> Result<()> {
    let Some(spec) = Spec::start("terminal_paste_rejected").await? else {
        return Ok(());
    };

    let outcome = async {
        spec.session
            .context
            .add_init_script(REJECT_CLIPBOARD_READ)
            .await?;
        let server = app::start(ServerOptions::default()).await?;
        let page = &spec.session.page;
        let errors = console::capture_errors(page).await?;
        let sent = ws::capture(page).await?.sent;
        open_echo(page, &server, &sent).await?;
        sent.clear();

        open_terminal_command_palette(page).await?;
        get_button(page, "Paste clipboard").tap(None).await?;

        poll::until(
            "the browser clipboard read to be attempted",
            Duration::from_secs(2),
            || async { Ok(clipboard_read_count(page).await? == 1) },
        )
        .await?;
        expect(dialog(page)).to_have_count(0).await?;
        expect(filter_has_text(
            &page.locator(handles::TOAST_BUTTON),
            "Clipboard access was denied",
        ))
        .to_be_visible()
        .await?;
        poll::advance(NO_INPUT_WINDOW).await;
        assert_eq!(sent.binary_count(), 0, "rejected paste sent PTY input");
        errors.assert_silent()
    }
    .await;

    spec.finish(outcome).await
}

async fn open_echo(page: &Page, server: &app::ServerProcess, sent: &ws::Frames) -> Result<()> {
    page.goto(&server.url("/?term=__mimux_echo__"), None)
        .await?;
    expect(page.locator(handles::TERM_HOST))
        .to_be_visible()
        .await?;
    poll::until_sync(
        "the PTY socket to send its initial resize frame",
        Duration::from_secs(8),
        || sent.text_contains("\"type\":\"resize\""),
    )
    .await
}

async fn clipboard_read_count(page: &Page) -> Result<u32> {
    Ok(page
        .evaluate("() => window.__clipboardReads", None::<&()>)
        .await?)
}
