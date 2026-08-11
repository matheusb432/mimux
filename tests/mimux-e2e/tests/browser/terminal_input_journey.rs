//! Mobile terminal input, clipboard paste, and shell closure.

use anyhow::Result;
use mimux_e2e::{
    app::{self, ServerOptions},
    console, handles, terminal,
};
use playwright_rs::expect;

use crate::support::{
    Spec, dialog, filter_has_text, focus_terminal, get_button, get_button_within,
    open_terminal_command_palette, seed_clipboard,
};

const PASTE_COMMAND: &str = "printf 'paste-marker\\n'\n";
const TYPED_COMMAND: &str = "printf 'typed-marker\\n'";

/// A user can open a shell, use mobile input controls, paste a command, and close the shell.
#[tokio::test]
async fn user_operates_and_closes_a_mobile_shell() -> Result<()> {
    let Some(spec) = Spec::start("terminal_input_journey").await? else {
        return Ok(());
    };

    let outcome = async {
        let server = app::start(ServerOptions::default()).await?;
        let page = &spec.session.page;
        let errors = console::capture_errors(page).await?;

        page.goto(&server.origin(), None).await?;
        expect(filter_has_text(
            &page.locator(handles::TERMINAL_PICKER_EYEBROW),
            "projects & shells",
        ))
        .to_be_visible()
        .await?;

        get_button(page, "New shell").click(None).await?;
        expect(page.locator(handles::TERM_HOST))
            .to_be_visible()
            .await?;
        expect(page.locator(handles::keybar_key("Ctrl")))
            .to_be_visible()
            .await?;

        focus_terminal(page).await?;
        seed_clipboard(page, PASTE_COMMAND).await?;
        open_terminal_command_palette(page).await?;
        get_button(page, "Paste clipboard").tap(None).await?;
        expect(dialog(page)).to_have_count(0).await?;
        terminal::expect_buffer_contains(page, "paste-marker").await?;

        get_button(page, "Hide keyboard").tap(None).await?;
        expect(get_button(page, "Show keyboard"))
            .to_be_enabled()
            .await?;
        get_button(page, "Show keyboard").tap(None).await?;
        page.locator(handles::keybar_key("Ctrl"))
            .click(None)
            .await?;
        page.keyboard().type_text("l", None).await?;
        page.keyboard().type_text(TYPED_COMMAND, None).await?;
        page.keyboard().press("Enter", None).await?;
        terminal::expect_buffer_contains(page, "typed-marker").await?;

        get_button(page, "Close terminal tab").click(None).await?;
        let confirmation = dialog(page);
        expect(confirmation.clone()).to_be_visible().await?;
        get_button_within(&confirmation, "Close")
            .click(None)
            .await?;
        expect(confirmation).to_have_count(0).await?;
        expect(filter_has_text(
            &page.locator(handles::TERMINAL_PICKER_EYEBROW),
            "projects & shells",
        ))
        .to_be_visible()
        .await?;
        errors.assert_silent()
    }
    .await;

    spec.finish(outcome).await
}
