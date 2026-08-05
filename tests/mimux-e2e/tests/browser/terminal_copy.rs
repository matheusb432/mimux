//! Explicit terminal selection and clipboard behavior.

use std::time::Duration;

use anyhow::{Result, bail};
use mimux_e2e::{
    app::{self, ServerOptions},
    browser::Engine,
    handles, pointer, poll, touch, ws,
};
use playwright_rs::{expect, protocol::Page};

use crate::support::{
    Spec, assert_terminal_focused, enter_terminal_selection, filter_has_text, focus_terminal,
};

const FIRST_LINE: &str = "alpha7";
const SECOND_LINE: &str = "beta8";
const REJECT_CLIPBOARD: &str = r"
    Object.defineProperty(navigator, 'clipboard', {
        configurable: true,
        value: {
            writeText: () => Promise.reject(new Error('injected clipboard rejection')),
        },
    });
";
#[tokio::test]
async fn empty_copy_warns_before_clipboard_write() -> Result<()> {
    let Some(spec) = Spec::start("terminal_copy_empty").await? else {
        return Ok(());
    };

    let outcome = async {
        let server = app::start(ServerOptions::default()).await?;
        let page = &spec.session.page;
        open_echo(page, &server).await?;

        enter_terminal_selection(page).await?;
        page.locator(handles::TERMINAL_COPY_SELECTION)
            .click(None)
            .await?;

        expect(filter_has_text(
            &page.locator(handles::TOAST_BUTTON),
            "Select terminal text first",
        ))
        .to_be_visible()
        .await?;
        expect(page.locator(handles::TERMINAL_COPY_SELECTION))
            .to_be_visible()
            .await?;
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}

#[tokio::test]
async fn user_activated_clipboard_write_reports_success() -> Result<()> {
    let Some(spec) = Spec::start("terminal_copy_success").await? else {
        return Ok(());
    };

    let outcome = async {
        let engine = Engine::from_env();
        if engine == Engine::Chromium {
            spec.session
                .context
                .grant_permissions(&["clipboard-read", "clipboard-write"], None)
                .await?;
        }
        let server = app::start(ServerOptions::default()).await?;
        let page = &spec.session.page;
        let sent = ws::capture(page).await?.sent;
        open_echo(page, &server).await?;
        let first_row = seed_adjacent_lines(page).await?;

        enter_terminal_selection(page).await?;
        let before_forward_drag = sent.binary_count();
        pointer::drag_terminal_cells(
            page,
            (1, first_row),
            (u32::try_from(SECOND_LINE.len())?, first_row + 1),
        )
        .await?;
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert_eq!(
            sent.binary_count(),
            before_forward_drag,
            "forward selection drag sent PTY bytes"
        );
        page.locator(handles::TERMINAL_COPY_SELECTION)
            .click(None)
            .await?;

        expect(filter_has_text(
            &page.locator(handles::TOAST_BUTTON),
            "Terminal selection copied",
        ))
        .to_be_visible()
        .await?;
        expect(page.locator(handles::TERMINAL_COMMAND_PALETTE))
            .to_be_visible()
            .await?;

        enter_terminal_selection(page).await?;
        let before_reverse_drag = sent.binary_count();
        pointer::drag_terminal_cells(
            page,
            (u32::try_from(SECOND_LINE.len())?, first_row + 1),
            (1, first_row),
        )
        .await?;
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert_eq!(
            sent.binary_count(),
            before_reverse_drag,
            "reverse selection drag sent PTY bytes"
        );
        page.locator(handles::TERMINAL_COPY_SELECTION)
            .click(None)
            .await?;
        expect(filter_has_text(
            &page.locator(handles::TOAST_BUTTON),
            "Terminal selection copied",
        ))
        .to_be_visible()
        .await?;

        enter_terminal_selection(page).await?;
        pointer::drag_terminal_cells(page, (1, first_row), (3, first_row)).await?;
        page.locator(handles::TERMINAL_CANCEL_SELECTION)
            .click(None)
            .await?;
        expect(page.locator(handles::TERMINAL_COMMAND_PALETTE))
            .to_be_visible()
            .await?;
        touch::tap(page, handles::TERM_HOST).await?;
        assert_terminal_focused(page, "terminal tap after selection cancel").await?;
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}

#[tokio::test]
async fn rejected_clipboard_write_retains_selection_without_success() -> Result<()> {
    let Some(spec) = Spec::start("terminal_copy_rejected").await? else {
        return Ok(());
    };

    let outcome = async {
        if Engine::from_env() == Engine::Webkit {
            spec.session
                .context
                .add_init_script(REJECT_CLIPBOARD)
                .await?;
        } else {
            spec.session.context.clear_permissions().await?;
        }
        let server = app::start(ServerOptions::default()).await?;
        let page = &spec.session.page;
        open_echo(page, &server).await?;
        let first_row = seed_adjacent_lines(page).await?;

        enter_terminal_selection(page).await?;
        pointer::drag_terminal_cells(page, (1, first_row), (3, first_row)).await?;
        page.locator(handles::TERMINAL_COPY_SELECTION)
            .click(None)
            .await?;
        expect(page.locator(handles::TERMINAL_COPY_SELECTION))
            .to_be_enabled()
            .await?;
        expect(filter_has_text(
            &page.locator(handles::TOAST_BUTTON),
            "Terminal selection copied",
        ))
        .to_have_count(0)
        .await?;
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}

async fn open_echo(page: &Page, server: &app::ServerProcess) -> Result<()> {
    page.goto(&server.url("/?term=__mimux_echo__"), None)
        .await?;
    expect(page.locator(handles::TERMINAL_SCREEN))
        .to_be_visible()
        .await?;
    expect(page.locator(handles::TERMINAL_COMMAND_PALETTE))
        .to_be_visible()
        .await?;
    Ok(())
}

async fn seed_adjacent_lines(page: &Page) -> Result<u32> {
    focus_terminal(page).await?;
    page.keyboard().type_text(FIRST_LINE, None).await?;

    poll::until(
        "the first line to reach xterm",
        Duration::from_secs(5),
        || async {
            Ok(terminal_rows(page)
                .await?
                .iter()
                .any(|row| row == FIRST_LINE))
        },
    )
    .await?;
    page.keyboard().press("Enter", None).await?;
    send_line_feed(page).await?;
    page.keyboard().type_text(SECOND_LINE, None).await?;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let rows = terminal_rows(page).await?;
        if let Some(index) = rows
            .windows(2)
            .position(|rows| rows == [FIRST_LINE, SECOND_LINE])
        {
            return Ok(u32::try_from(index)? + 1);
        }
        if tokio::time::Instant::now() >= deadline {
            bail!("adjacent terminal rows not found in {rows:?}");
        }
        tokio::time::sleep(poll::INTERVAL).await;
    }
}

async fn send_line_feed(page: &Page) -> Result<()> {
    page.locator(handles::keybar_key("Ctrl"))
        .dispatch_event("click", None)
        .await?;
    page.keyboard().type_text("j", None).await?;
    Ok(())
}

async fn terminal_rows(page: &Page) -> Result<Vec<String>> {
    Ok(page
        .locator(".xterm-rows > div")
        .all_text_contents()
        .await?
        .into_iter()
        .map(|row| row.replace('\u{a0}', " ").trim_end().to_owned())
        .collect())
}
