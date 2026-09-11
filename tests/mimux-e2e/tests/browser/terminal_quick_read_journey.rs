//! Quick-reading a terminal-detected file without widening the Files filter.

use anyhow::{Context as _, Result, ensure};
use mimux_e2e::{
    app::{self, ProfileFileFilterSeed, ServerOptions, TrackedProjectSeed},
    console, handles, terminal,
};
use playwright_rs::{expect, expect_page};

use crate::support::{Spec, dialog, focus_terminal, get_button};

const NOTE_NAME: &str = "agent-note.txt";
const NOTE_BODY: &str = "A quick-read note outside the active profile.\n";
const QUICK_READ_SCROLL_GAP_PIXELS: f64 = 16.0;
const LAYOUT_TOLERANCE_PIXELS: f64 = 0.01;

/// A user can open a detected file over the terminal without enabling all files.
#[tokio::test]
async fn detected_file_opens_in_the_shared_file_viewer_shelf() -> Result<()> {
    let Some(spec) = Spec::start("terminal_quick_read_journey").await? else {
        return Ok(());
    };

    let outcome = async {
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
        let server = app::start(options).await?;
        let page = &spec.session.page;
        let errors = console::capture_errors(page).await?;

        server.authorize(page).await?;

        page.goto(&server.url("/?term=quick_read"), None).await?;
        expect_page(page)
            .to_have_url(&server.url("/terminal?term=quick_read"))
            .await?;
        expect(page.locator(handles::TERMINAL_SCREEN))
            .to_be_visible()
            .await?;

        focus_terminal(page).await?;
        page.keyboard().type_text(note_path, None).await?;
        page.keyboard().press("Enter", None).await?;
        terminal::expect_buffer_contains(page, note_path).await?;

        let recent_files = get_button(page, "Open recent files (1)");
        expect(recent_files.clone()).to_contain_text("1").await?;
        let recent_files_layout = recent_files
            .bounding_box()
            .await?
            .context("recent-files control has no layout box")?;
        let scroll_joystick = page.locator(handles::TERMINAL_SCROLL_JOYSTICK);
        let scroll_joystick_layout = scroll_joystick
            .bounding_box()
            .await?
            .context("scroll joystick has no layout box")?;
        let quick_read_scroll_gap_pixels =
            scroll_joystick_layout.y - (recent_files_layout.y + recent_files_layout.height);
        ensure!(
            (quick_read_scroll_gap_pixels - QUICK_READ_SCROLL_GAP_PIXELS).abs()
                <= LAYOUT_TOLERANCE_PIXELS,
            "recent-files control must sit {QUICK_READ_SCROLL_GAP_PIXELS}px above the scroll joystick; got {quick_read_scroll_gap_pixels}px",
        );
        recent_files.click(None).await?;
        expect(page.locator(handles::TERMINAL_RECENT_FILES_MENU))
            .to_be_visible()
            .await?;
        let recent_file = get_button(page, "Read agent-note.txt");
        expect(recent_file.locator("[data-file-icon=\"text\"]"))
            .to_be_visible()
            .await?;
        recent_file.click(None).await?;

        expect(page.locator(handles::BOTTOM_SHELF))
            .to_have_attribute("data-state", "open")
            .await?;
        expect(dialog(page))
            .to_have_attribute("aria-label", NOTE_NAME)
            .await?;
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
