//! Opening an ad-hoc shell and closing it through the confirm gate.

use std::time::Duration;

use anyhow::Result;
use mimux_e2e::{
    app::{self, ServerOptions},
    console, handles, poll, ws,
};
use playwright_rs::expect;

use crate::support::{
    Spec, attach_verdicts, dialog, filter_has_text, get_button, get_button_within,
};

/// How long to wait for the server's mode verdict before touching the close
/// control.
const MODE_VERDICT_TIMEOUT: Duration = Duration::from_secs(10);

#[tokio::test]
async fn new_shell_opens_in_home_and_closes_through_confirm() -> Result<()> {
    let Some(spec) = Spec::start("terminal_new_shell").await? else {
        return Ok(());
    };

    let outcome = async {
        let server = app::start(ServerOptions::default()).await?;
        let page = &spec.session.page;
        let errors = console::capture_errors(page).await?;
        let traffic = ws::capture(page).await?;

        // With no `?term=`, the boot route is the terminal picker.
        page.goto(&server.origin(), None).await?;
        expect(filter_has_text(
            &page.locator(handles::TERMINAL_PICKER_EYEBROW),
            "projects & shells",
        ))
        .to_be_visible()
        .await?;

        // The header action opens an ad-hoc shell with no cwd, which the server
        // resolves to a plain shell in $HOME.
        get_button(page, "New shell").click(None).await?;
        expect(page.locator(handles::TERM_HOST))
            .to_be_visible()
            .await?;
        poll::until_sync(
            "the PTY socket to send its initial resize frame",
            Duration::from_secs(8),
            || traffic.sent.text_contains("\"type\":\"resize\""),
        )
        .await?;
        errors.assert_silent()?;

        // An ad-hoc shell always answers attach:false, so the close control
        // must take the confirm path.
        poll::until_sync(
            "the server to report an attach:false mode verdict",
            MODE_VERDICT_TIMEOUT,
            || attach_verdicts(&traffic.received).contains(&false),
        )
        .await?;
        assert!(
            !attach_verdicts(&traffic.received).contains(&true),
            "an ad-hoc shell must never report attach:true"
        );

        let close = get_button(page, "Close terminal tab");
        expect(close.clone()).to_be_visible().await?;
        close.click(None).await?;

        // Confirm rather than cancel: this is the reentrant-dispose path.
        let confirm = dialog(page);
        expect(confirm.clone()).to_be_visible().await?;
        get_button_within(&confirm, "Close").click(None).await?;

        expect(dialog(page)).to_have_count(0).await?;
        expect(filter_has_text(
            &page.locator(handles::TERMINAL_PICKER_EYEBROW),
            "projects & shells",
        ))
        .to_be_visible()
        .await?;
        expect(page.get_by_text("No tabs yet. Open a shell from the header.", false))
            .to_be_visible()
            .await?;
        errors.assert_silent()
    }
    .await;

    spec.finish(outcome).await
}

#[tokio::test]
async fn open_shell_remains_available_when_profiles_fail() -> Result<()> {
    let Some(spec) = Spec::start("terminal_new_shell_profiles_error").await? else {
        return Ok(());
    };

    let outcome = async {
        let server = app::start(ServerOptions::default()).await?;
        let page = &spec.session.page;
        page.route(
            "**/profiles",
            |route| async move { route.abort(None).await },
        )
        .await?;

        page.goto(&server.origin(), None).await?;
        expect(page.get_by_text("network error - is the box reachable?", false))
            .to_be_visible()
            .await?;

        get_button(page, "New shell").click(None).await?;
        expect(page.locator(handles::TERM_HOST))
            .to_be_visible()
            .await?;

        get_button(page, "Open another terminal")
            .click(None)
            .await?;
        expect(page.get_by_text("network error - is the box reachable?", false))
            .to_be_visible()
            .await?;
        let open_shell = page.locator(handles::SESSION_BUTTON);
        expect(open_shell.clone()).to_have_count(1).await?;
        open_shell.click(None).await?;
        expect(page.locator(handles::TERM_HOST))
            .to_be_visible()
            .await?;
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}
