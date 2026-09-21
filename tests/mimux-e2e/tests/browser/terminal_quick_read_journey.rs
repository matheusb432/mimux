//! Quick-reading a terminal-detected file without widening the Files filter.

use anyhow::{Context as _, Result};
use mimux_e2e::{
    app::{ProfileFileFilterSeed, ServerOptions, TrackedProjectSeed},
    console, handles,
    spec::Spec,
    terminal,
};
use playwright_rs::{expect, expect_page};

use crate::support::{focus_terminal, get_button, get_dialog};

const NOTE_NAME: &str = "agent-note.txt";
const NOTE_BODY: &str = "A quick-read note outside the active profile.\n";

/// A user can open a detected file over the terminal without enabling all files.
#[tokio::test]
async fn detected_file_opens_in_the_shared_file_viewer_shelf() -> Result<()> {
    let home = tempfile::tempdir()?;
    let project_path = home.path().join("terminal-project");
    std::fs::create_dir(&project_path)?;
    let note_path = home.path().join(NOTE_NAME);
    std::fs::write(&note_path, NOTE_BODY)?;
    let note_path = note_path
        .to_str()
        .context("quick-read fixture path is not UTF-8")?;
    let options = ServerOptions::tracked_profile(
        "work",
        vec![TrackedProjectSeed::new(
            project_path,
            "TRM",
            "terminal-project",
            "quick_read",
        )],
        ProfileFileFilterSeed::ProfileProjects,
    )?;
    let spec = Spec::start("terminal_quick_read_journey", options).await?;
    let outcome = async {
        let server = &spec.server;
        let page = &spec.session.page;
        let errors = console::capture_errors(page).await?;

        server.authorize(page).await?;

        page.goto(&server.url("/?term=quick_read"), None).await?;
        expect_page(page)
            .to_have_url(&server.url("/workspaces/projects/trm/1/terminal"))
            .await?;
        expect(page.locator(handles::TERMINAL_SCREEN))
            .to_be_visible()
            .await?;

        focus_terminal(page).await?;
        page.keyboard().type_text(note_path, None).await?;
        page.keyboard().press("Enter", None).await?;
        terminal::expect_output_contains(page, note_path).await?;

        let recent_files = get_button(page, "Open recent files (1)");
        expect(recent_files.clone()).to_contain_text("1").await?;
        recent_files.tap(None).await?;
        expect(page.locator(handles::TERMINAL_RECENT_FILES_MENU))
            .to_be_visible()
            .await?;
        let recent_file = get_button(page, "Read agent-note.txt");
        recent_file.click(None).await?;

        expect(get_dialog(page, NOTE_NAME)).to_be_visible().await?;
        expect(page.locator(handles::FILES_SOURCE_PREVIEW))
            .to_contain_text(NOTE_BODY.trim())
            .await?;
        expect(page.locator(handles::XTERM_HELPER_TEXTAREA))
            .not()
            .to_be_focused()
            .await?;
        errors.assert_silent()
    }
    .await;

    spec.finish(outcome).await
}
