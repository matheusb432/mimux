//! Mobile terminal input, clipboard paste, and session closure.

use std::time::Duration;

use anyhow::Result;
use mimux_e2e::{
    app::{self, ProfileFileFilterSeed, ServerOptions, TrackedProjectSeed},
    console, handles, poll, terminal,
};
use playwright_rs::expect;

use crate::support::{
    Spec, dialog, filter_has_text, focus_terminal, get_button, open_terminal_command_palette,
    seed_clipboard,
};

const PASTE_COMMAND: &str = "printf 'paste-marker\\n'\n";
const TYPED_COMMAND: &str = "printf 'typed-marker\\n'";
const HELD_BACKSPACE_PROBE: &str = "repeat-0123456789";
const SINGLE_BACKSPACE_RESULT: &str = "repeat-012345678";

/// A user can open a tmux session, use mobile input controls, paste a command, and close it.
#[tokio::test]
async fn user_operates_and_closes_a_mobile_tmux_session() -> Result<()> {
    let Some(spec) = Spec::start("terminal_input_journey").await? else {
        return Ok(());
    };

    let outcome = async {
        let workspace = tempfile::tempdir()?;
        let project_path = workspace.path().join("mobile");
        std::fs::create_dir(&project_path)?;
        let options = ServerOptions::tracked_profile(
            "work",
            vec![TrackedProjectSeed::new(
                &project_path,
                "MOB",
                "mobile",
                "mobile-work",
            )],
            ProfileFileFilterSeed::ProfileProjects,
        )?;
        let server = app::start(options).await?;
        let page = &spec.session.page;
        let errors = console::capture_errors(page).await?;

        page.goto(&server.origin(), None).await?;
        expect(filter_has_text(
            &page.locator(handles::TERMINAL_PICKER_EYEBROW),
            "Projects",
        ))
        .to_be_visible()
        .await?;

        page.locator(format!(
            "{}[data-tab-name=\"mobile-work\"]",
            handles::SESSION_BUTTON.selector()
        ))
        .click(None)
        .await?;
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
        let control_key = page.locator(handles::keybar_key("Ctrl"));
        control_key.click(None).await?;
        expect(control_key.clone())
            .to_have_attribute("aria-pressed", "true")
            .await?;
        page.keyboard().type_text("l", None).await?;
        expect(control_key)
            .to_have_attribute("aria-pressed", "false")
            .await?;

        page.keyboard()
            .type_text(HELD_BACKSPACE_PROBE, None)
            .await?;
        terminal::expect_buffer_contains(page, HELD_BACKSPACE_PROBE).await?;
        page.keyboard().down("Backspace").await?;
        let repeated = poll::until(
            "a held native Backspace to erase more than one character",
            Duration::from_secs(2),
            || async {
                Ok(!terminal::snapshot(page)
                    .await?
                    .cursor_line
                    .contains(SINGLE_BACKSPACE_RESULT))
            },
        )
        .await;
        let released = page.keyboard().up("Backspace").await;
        repeated?;
        released?;
        page.keyboard().press("Control+U", None).await?;

        page.keyboard().type_text(TYPED_COMMAND, None).await?;
        page.keyboard().press("Enter", None).await?;
        terminal::expect_buffer_contains(page, "typed-marker").await?;

        get_button(page, "Close terminal tab").click(None).await?;
        expect(dialog(page)).to_have_count(0).await?;
        expect(filter_has_text(
            &page.locator(handles::TERMINAL_PICKER_EYEBROW),
            "Projects",
        ))
        .to_be_visible()
        .await?;
        errors.assert_silent()
    }
    .await;

    spec.finish(outcome).await
}
