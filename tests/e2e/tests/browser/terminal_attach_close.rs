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
        // `attachy` is live per the fake zellij, so opening it resolves to an
        // AttachSession: closing only detaches, so it takes the instant path.
        let multiplexer = fixtures::zellij(&["attachy"])?;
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

#[tokio::test]
async fn a_plain_shell_tab_confirms_before_closing() -> Result<()> {
    let Some(spec) = Spec::start("terminal_attach_close_plain").await? else {
        return Ok(());
    };

    let outcome = async {
        // `plainsh` is not in the live set, so it resolves to a plain shell.
        // Closing kills the process, so it must confirm first.
        let multiplexer = fixtures::zellij(&["attachy"])?;
        let server = app::start(ServerOptions {
            multiplexer: Some(multiplexer),
            ..ServerOptions::default()
        })
        .await?;
        let page = &spec.session.page;
        let traffic = ws::capture(page).await?;

        page.goto(&server.url("/?term=plainsh"), None).await?;
        expect(page.locator(handles::TERM_HOST))
            .to_be_visible()
            .await?;

        poll::until_sync(
            "the server to report an attach:false mode verdict",
            MODE_VERDICT_TIMEOUT,
            || attach_verdicts(&traffic.received).contains(&false),
        )
        .await?;
        assert!(
            !attach_verdicts(&traffic.received).contains(&true),
            "a plain shell must never report attach:true"
        );

        let close = close_button(page, "plainsh");
        expect(close.clone()).to_be_visible().await?;
        close.clone().click(None).await?;

        // The confirm gate opens and the tab survives until it is confirmed.
        let confirm = dialog(page);
        expect(confirm.clone()).to_be_visible().await?;
        expect(filter_has_text(&confirm, "Close shell?"))
            .to_be_visible()
            .await?;
        expect(close).to_be_visible().await?;

        // The dialog must portal to <body>. Rendered inside the tab strip,
        // WebKit's composited scroller stacks the fixed overlay under the
        // terminal.
        expect(page.locator(handles::dialog_within(handles::TERMINAL_TABS)))
            .to_have_count(0)
            .await?;

        get_button_within(&confirm, "Close").click(None).await?;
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
