//! Touch gestures on a plain shell must not leak SGR mouse reports.

use std::time::Duration;

use anyhow::Result;
use mimux_e2e::{
    app::{self, ServerOptions},
    console, handles, poll, touch, ws,
};
use playwright_rs::{
    expect,
    protocol::{AriaRole, GetByRoleOptions},
};

use crate::support::{Spec, dialog, get_button, get_button_within};

/// SGR mouse-report prefixes the terminal must never emit here: wheel up,
/// wheel down, and left button.
const SGR_WHEEL_UP: &[u8] = b"\x1b[<65;";
const SGR_WHEEL_DOWN: &[u8] = b"\x1b[<64;";
const SGR_LEFT_BUTTON: &[u8] = b"\x1b[<0;";

/// A negative assertion needs a window to be negative in. Nothing can be polled
/// for here: the test is that no frame arrives, so it waits a bounded moment and
/// then checks. Each check is paired with a positive landmark asserted earlier.
const NO_FRAME_WINDOW: Duration = Duration::from_millis(400);

#[tokio::test]
async fn touch_gestures_send_no_sgr_mouse_reports_on_a_plain_shell() -> Result<()> {
    let Some(spec) = Spec::start("terminal_touch").await? else {
        return Ok(());
    };

    let outcome = async {
        let server = app::start(ServerOptions::default()).await?;
        let page = &spec.session.page;
        let errors = console::capture_errors(page).await?;
        let sent = ws::capture(page).await?.sent;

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
        .await?;

        // The touch-driven scroll gesture was dropped; the analog roller is the
        // only way to move scrollback, so a two-finger swipe sends no wheel
        // frames at all.
        touch::swipe_up_two_fingers(page, handles::TERM_HOST).await?;
        assert!(
            !sent.contains_sequence(SGR_WHEEL_UP),
            "swipe sent a wheel-up report"
        );
        assert!(
            !sent.contains_sequence(SGR_WHEEL_DOWN),
            "swipe sent a wheel-down report"
        );

        // A single tap only refocuses the terminal. Mouse tracking is never
        // enabled on a plain shell, so no button report may leak.
        touch::tap(page, handles::TERM_HOST).await?;
        poll::advance(NO_FRAME_WINDOW).await;
        assert!(
            !sent.contains_sequence(SGR_LEFT_BUTTON),
            "tap sent a button report"
        );

        // Dragging the roller routes to xterm's local scrollback on a plain
        // shell, which sends no frame at all.
        let before_roller = sent.binary_count();
        touch::drag_down_holding(page, handles::SCROLL_ROLLER_KNOB, 60.0).await?;
        poll::advance(NO_FRAME_WINDOW).await;
        assert!(
            !sent.contains_sequence_from(before_roller, SGR_WHEEL_UP),
            "the roller sent a wheel report"
        );
        touch::release(page, handles::SCROLL_ROLLER_KNOB).await?;

        errors.assert_silent()
    }
    .await;

    spec.finish(outcome).await
}

#[tokio::test]
async fn cancelling_the_close_confirmation_leaves_the_tab_open() -> Result<()> {
    let Some(spec) = Spec::start("terminal_touch_close_cancel").await? else {
        return Ok(());
    };

    let outcome = async {
        let server = app::start(ServerOptions::default()).await?;
        let page = &spec.session.page;
        let sent = ws::capture(page).await?.sent;

        // The echo shell is a plain, non-attach shell, so closing its active
        // tab must confirm first.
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
        .await?;

        let close = get_button(page, "Close terminal tab");
        expect(close.clone()).to_be_visible().await?;
        close.click(None).await?;

        let confirm = page.get_by_role(
            AriaRole::Alertdialog,
            Some(GetByRoleOptions::default().name("Close shell?").exact(true)),
        );
        expect(confirm.clone()).to_be_visible().await?;
        expect(confirm.clone())
            .to_contain_text("Closing this tab ends the shell")
            .await?;

        let cancel_button = get_button_within(&confirm, "Cancel");
        expect(cancel_button).to_be_visible().await?;
        let cancel = page.locator(handles::DIALOG_CONFIRMATION_CANCEL);
        expect(cancel.clone()).to_be_focused().await?;
        cancel.click(None).await?;
        expect(dialog(page)).to_have_count(0).await?;
        expect(page.locator(format!(
            "{}[aria-label=\"Close terminal tab\"]",
            handles::DIALOG_CONFIRMATION_TRIGGER.selector()
        )))
        .to_be_focused()
        .await?;
        expect(page.locator(handles::TERMINAL_TAB_ITEM))
            .to_have_count(1)
            .await?;
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}
