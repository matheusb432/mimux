//! Explicit terminal selection and clipboard behavior.

use std::time::Duration;

use anyhow::{Result, bail};
use playwright_rs::{expect, protocol::Page};
use sapp_e2e::{
    app::{self, ServerOptions},
    browser::Engine,
    handles, pointer, poll, touch, ws,
};

use crate::support::{Spec, assert_terminal_focused, filter_has_text, focus_terminal};

const FIRST_LINE: &str = "alpha7";
const SECOND_LINE: &str = "beta8";
const EXPECTED_SELECTION: &str = "alpha7\nbeta8";
const DELAY_TERMINAL_FONT: &str = r"
    window.__releaseTerminalFont = null;
    Object.defineProperty(document.fonts, 'load', {
        configurable: true,
        value: () => new Promise((resolve) => {
            window.__releaseTerminalFont = () => resolve([]);
        }),
    });
";
const RECORD_CLIPBOARD: &str = r"
    window.__clipboardWrites = [];
    Object.defineProperty(navigator, 'clipboard', {
        configurable: true,
        value: {
            writeText: async (text) => { window.__clipboardWrites.push(text); },
            readText: async () => window.__clipboardWrites.at(-1) ?? '',
        },
    });
";
const REJECT_CLIPBOARD: &str = r"
    window.__clipboardAttempts = [];
    Object.defineProperty(navigator, 'clipboard', {
        configurable: true,
        value: {
            writeText: (text) => {
                window.__clipboardAttempts.push(text);
                return Promise.reject(new Error('injected clipboard rejection'));
            },
        },
    });
";
#[tokio::test]
async fn select_enables_only_after_xterm_mounts() -> Result<()> {
    let Some(spec) = Spec::start("terminal_select_mount").await? else {
        return Ok(());
    };

    let outcome = async {
        spec.session
            .context
            .add_init_script(DELAY_TERMINAL_FONT)
            .await?;
        let server = app::start(ServerOptions::default()).await?;
        let page = &spec.session.page;
        page.goto(&server.url("/?term=__sapp_echo__"), None).await?;

        let select = page.locator(handles::TERMINAL_SELECT);
        expect(select.clone()).to_be_disabled().await?;
        page.evaluate::<(), serde_json::Value>("() => window.__releaseTerminalFont()", None)
            .await?;
        expect(select).to_be_enabled().await?;
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}

#[tokio::test]
async fn forward_and_reverse_selection_preserve_text_without_pty_mouse_bytes() -> Result<()> {
    let Some(spec) = Spec::start("terminal_copy_directions").await? else {
        return Ok(());
    };

    let outcome = async {
        spec.session
            .context
            .add_init_script(RECORD_CLIPBOARD)
            .await?;
        let server = app::start(ServerOptions::default()).await?;
        let page = &spec.session.page;
        let sent = ws::capture(page).await?.sent;
        open_echo(page, &server).await?;
        let first_row = seed_adjacent_lines(page).await?;

        page.locator(handles::TERMINAL_SELECT).click(None).await?;
        let before_drag = sent.binary_count();
        pointer::drag_terminal_cells(
            page,
            (1, first_row),
            (u32::try_from(SECOND_LINE.len())?, first_row + 1),
        )
        .await?;
        tokio::time::sleep(Duration::from_millis(150)).await;
        assert_eq!(
            sent.binary_count(),
            before_drag,
            "selection drag sent PTY bytes"
        );
        page.locator(handles::TERMINAL_COPY_SELECTION)
            .click(None)
            .await?;
        wait_for_clipboard_writes(page, 1).await?;
        assert_eq!(clipboard_writes(page).await?, [EXPECTED_SELECTION]);

        page.locator(handles::TERMINAL_SELECT).click(None).await?;
        pointer::drag_terminal_cells(
            page,
            (u32::try_from(SECOND_LINE.len())?, first_row + 1),
            (1, first_row),
        )
        .await?;
        page.locator(handles::TERMINAL_COPY_SELECTION)
            .click(None)
            .await?;
        wait_for_clipboard_writes(page, 2).await?;
        assert_eq!(
            clipboard_writes(page).await?,
            [EXPECTED_SELECTION, EXPECTED_SELECTION]
        );

        page.locator(handles::TERMINAL_SELECT).click(None).await?;
        pointer::drag_terminal_cells(page, (1, first_row), (3, first_row)).await?;
        page.locator(handles::TERMINAL_CANCEL_SELECTION)
            .click(None)
            .await?;
        expect(page.locator(handles::TERMINAL_SELECT))
            .to_be_visible()
            .await?;
        page.locator(handles::TERMINAL_SELECT).click(None).await?;
        page.locator(handles::TERMINAL_COPY_SELECTION)
            .click(None)
            .await?;
        expect(filter_has_text(
            &page.locator(handles::TOAST_BUTTON),
            "Select terminal text first",
        ))
        .to_be_visible()
        .await?;
        page.locator(handles::TERMINAL_CANCEL_SELECTION)
            .click(None)
            .await?;
        touch::tap(page, handles::TERM_HOST).await?;
        assert_terminal_focused(page, "terminal tap after selection cancel").await?;
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}

#[tokio::test]
async fn empty_copy_warns_without_invoking_the_clipboard() -> Result<()> {
    let Some(spec) = Spec::start("terminal_copy_empty").await? else {
        return Ok(());
    };

    let outcome = async {
        spec.session
            .context
            .add_init_script(RECORD_CLIPBOARD)
            .await?;
        let server = app::start(ServerOptions::default()).await?;
        let page = &spec.session.page;
        open_echo(page, &server).await?;

        page.locator(handles::TERMINAL_SELECT).click(None).await?;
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
        assert!(clipboard_writes(page).await?.is_empty());
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}

#[tokio::test]
async fn user_activated_clipboard_write_preserves_embedded_newlines() -> Result<()> {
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
        open_echo(page, &server).await?;
        let first_row = seed_adjacent_lines(page).await?;

        page.locator(handles::TERMINAL_SELECT).click(None).await?;
        pointer::drag_terminal_cells(
            page,
            (1, first_row),
            (u32::try_from(SECOND_LINE.len())?, first_row + 1),
        )
        .await?;
        page.locator(handles::TERMINAL_COPY_SELECTION)
            .click(None)
            .await?;

        expect(filter_has_text(
            &page.locator(handles::TOAST_BUTTON),
            "Terminal selection copied",
        ))
        .to_be_visible()
        .await?;
        if engine == Engine::Chromium {
            let copied: String = page
                .evaluate("() => navigator.clipboard.readText()", None::<&()>)
                .await?;
            assert_eq!(copied, EXPECTED_SELECTION);
        }
        expect(page.locator(handles::TERMINAL_SELECT))
            .to_be_visible()
            .await?;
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
        spec.session
            .context
            .add_init_script(REJECT_CLIPBOARD)
            .await?;
        let server = app::start(ServerOptions::default()).await?;
        let page = &spec.session.page;
        open_echo(page, &server).await?;
        let first_row = seed_adjacent_lines(page).await?;

        page.locator(handles::TERMINAL_SELECT).click(None).await?;
        pointer::drag_terminal_cells(page, (1, first_row), (3, first_row)).await?;
        page.locator(handles::TERMINAL_COPY_SELECTION)
            .click(None)
            .await?;
        poll::until(
            "the rejected clipboard mock to receive one write",
            Duration::from_secs(2),
            || async { Ok(clipboard_attempts(page).await?.len() == 1) },
        )
        .await?;

        expect(page.locator(handles::TERMINAL_COPY_SELECTION))
            .to_be_visible()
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
    page.goto(&server.url("/?term=__sapp_echo__"), None).await?;
    expect(page.locator(handles::TERMINAL_SCREEN))
        .to_be_visible()
        .await?;
    expect(page.locator(handles::TERMINAL_SELECT))
        .to_be_enabled()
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
    page.evaluate::<(), serde_json::Value>(
        r"() => {
            const button = Array.from(document.querySelectorAll('nav.keybar .key'))
                .find((candidate) => candidate.textContent?.trim() === 'Ctrl');
            if (!(button instanceof HTMLButtonElement)) {
                throw new Error('Ctrl keybar button is missing');
            }
            button.click();
        }",
        None,
    )
    .await?;
    page.keyboard().type_text("j", None).await?;
    Ok(())
}

async fn terminal_rows(page: &Page) -> Result<Vec<String>> {
    page.evaluate(
        r"() => Array.from(
            document.querySelectorAll('.xterm-rows > div'),
            (row) => (row.textContent ?? '').replaceAll('\u00a0', ' ').trimEnd(),
        )",
        None::<&()>,
    )
    .await
    .map_err(Into::into)
}

async fn clipboard_writes(page: &Page) -> Result<Vec<String>> {
    page.evaluate("() => window.__clipboardWrites ?? []", None::<&()>)
        .await
        .map_err(Into::into)
}

async fn clipboard_attempts(page: &Page) -> Result<Vec<String>> {
    page.evaluate("() => window.__clipboardAttempts ?? []", None::<&()>)
        .await
        .map_err(Into::into)
}

async fn wait_for_clipboard_writes(page: &Page, count: usize) -> Result<()> {
    poll::until(
        "the clipboard mock to receive copied text",
        Duration::from_secs(2),
        || async { Ok(clipboard_writes(page).await?.len() == count) },
    )
    .await
}
