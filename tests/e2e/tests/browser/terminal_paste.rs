//! Long-press clipboard paste through the served terminal and echo PTY.

use std::time::Duration;

use anyhow::Result;
use mimux_e2e::{
    app::{self, ServerOptions},
    handles, poll, touch, ws,
};
use playwright_rs::{expect, protocol::Page};

use crate::support::{Spec, dialog};

const NO_INPUT_WINDOW: Duration = Duration::from_millis(400);

const RECORD_CLIPBOARD_READ: &str = r"
    window.__clipboardReads = 0;
    Object.defineProperty(navigator, 'clipboard', {
        configurable: true,
        value: {
            readText: async () => {
                window.__clipboardReads += 1;
                return 'paste-alpha\npaste-beta';
            },
        },
    });
";

#[tokio::test]
async fn stationary_hold_does_not_request_clipboard_paste() -> Result<()> {
    let Some(spec) = Spec::start("terminal_paste_disabled").await? else {
        return Ok(());
    };

    let outcome = async {
        spec.session
            .context
            .add_init_script(RECORD_CLIPBOARD_READ)
            .await?;
        let server = app::start(ServerOptions::default()).await?;
        let page = &spec.session.page;
        let sent = ws::capture(page).await?.sent;
        open_echo(page, &server, &sent).await?;
        sent.clear();

        touch::press_holding(page, handles::TERM_HOST).await?;
        expect(dialog(page)).to_have_count(0).await?;
        touch::release(page, handles::TERM_HOST).await?;
        assert_eq!(clipboard_read_count(page).await?, 0);
        poll::advance(NO_INPUT_WINDOW).await;
        assert_eq!(
            sent.binary_count(),
            0,
            "disabled clipboard paste sent PTY input"
        );
        Ok(())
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
