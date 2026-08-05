//! Whether closing a terminal tab detaches a live session or kills a shell.

use std::time::Duration;

use anyhow::Result;
use mimux_e2e::{
    app::{self, ServerOptions},
    fixtures, handles, poll, ws,
};
use playwright_rs::expect;

use crate::support::{Spec, attach_verdicts, dialog, filter_has_text, get_button_within};

/// How long to wait for the server's mode verdict before touching the close
/// control. Waiting for the real frame is what makes the branch deterministic
/// rather than a race against the `None` default.
const MODE_VERDICT_TIMEOUT: Duration = Duration::from_secs(10);

/// The close control inside the tab named `tab`.
fn close_button(
    page: &playwright_rs::protocol::Page,
    tab: &str,
) -> playwright_rs::protocol::Locator {
    get_button_within(
        &page.locator(handles::terminal_tab(tab)),
        "Close terminal tab",
    )
}

#[tokio::test]
async fn an_attached_live_session_tab_closes_instantly() -> Result<()> {
    let Some(spec) = Spec::start("terminal_attach_close_attached").await? else {
        return Ok(());
    };

    let outcome = async {
        // `attachy` is live per the fake tmux, so opening it resolves to an
        // AttachSession: closing only detaches, so it takes the instant path.
        let multiplexer = fixtures::tmux(&["attachy"])?;
        let server = app::start(ServerOptions {
            multiplexer: Some(multiplexer),
            ..ServerOptions::default()
        })
        .await?;
        let page = &spec.session.page;
        let traffic = ws::capture(page).await?;

        page.goto(&server.url("/?term=attachy"), None).await?;
        expect(page.locator(handles::TERM_HOST))
            .to_be_visible()
            .await?;

        poll::until_sync(
            "the server to report an attach:true mode verdict",
            MODE_VERDICT_TIMEOUT,
            || attach_verdicts(&traffic.received).contains(&true),
        )
        .await?;
        assert!(
            !attach_verdicts(&traffic.received).contains(&false),
            "a live-session tab must never report attach:false"
        );

        let close = close_button(page, "attachy");
        expect(close.clone()).to_be_visible().await?;
        close.click(None).await?;

        // Instant close: no confirm dialog, and as the only open tab the close
        // navigates straight back to the picker.
        expect(dialog(page)).to_have_count(0).await?;
        expect(filter_has_text(
            &page.locator(handles::TERMINAL_PICKER_EYEBROW),
            "projects & shells",
        ))
        .to_be_visible()
        .await?;
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}
