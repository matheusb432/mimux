//! Terminal selection and Files preview through the system clipboard.

use anyhow::{Context as _, Result, ensure};
use mimux_e2e::{
    app::{self, ProfileFileFilterSeed, ProfileSeed, ServerOptions, TrackedProjectSeed},
    browser::Engine,
    handles, pointer, terminal,
};
use playwright_rs::{expect, protocol::GrantPermissionsOptions};

use crate::support::{Spec, filter_has_text, focus_terminal, get_button};

const FIXTURE_NAME: &str = "journey.txt";
const FIXTURE_BODY: &str = "opened from the terminal clipboard journey\n";
const PHONE_COLUMNS_MAX: u32 = 40;

async fn grant_clipboard_permissions(spec: &Spec, server: &app::ServerProcess) -> Result<()> {
    if Engine::from_env() == Engine::Chromium {
        spec.session
            .context
            .grant_permissions(
                &["clipboard-read", "clipboard-write"],
                GrantPermissionsOptions::default().origin(server.origin()),
            )
            .await?;
    }
    Ok(())
}

/// A user can copy a path from terminal output and open that path in Files.
#[tokio::test]
async fn copied_terminal_path_opens_in_files() -> Result<()> {
    let Some(spec) = Spec::start("terminal_to_files_journey").await? else {
        return Ok(());
    };

    let outcome = async {
        let home = tempfile::tempdir()?;
        let terminal_project_path = home.path().join("terminal-project");
        std::fs::create_dir(&terminal_project_path)?;
        let fixture_path = home.path().join(FIXTURE_NAME);
        std::fs::write(&fixture_path, FIXTURE_BODY)?;
        let fixture_path = fixture_path
            .to_str()
            .context("terminal journey path is not UTF-8")?
            .to_owned();
        ensure!(
            fixture_path.is_ascii(),
            "terminal journey path must occupy one cell per character"
        );
        let path_columns = u32::try_from(fixture_path.len())?;
        ensure!(
            path_columns <= PHONE_COLUMNS_MAX,
            "terminal journey path is {path_columns} columns, expected at most {PHONE_COLUMNS_MAX}"
        );

        let mut options = ServerOptions::tracked_projects(vec![TrackedProjectSeed::new(
            terminal_project_path,
            "TRM",
            "terminal-project",
            "files_work",
        )])?;
        options.cwd = Some(home.path().to_path_buf());
        options.home = Some(home.path().to_path_buf());
        options.profile = Some(ProfileSeed {
            profile_name: "files".into(),
            project_ids: Vec::new(),
            file_filter: ProfileFileFilterSeed::AllFiles,
        });
        let server = app::start(options).await?;
        grant_clipboard_permissions(&spec, &server).await?;

        let page = &spec.session.page;
        let errors = mimux_e2e::console::capture_errors(page).await?;
        server.authorize(page).await?;
        page.goto(&server.url("/?term=files_work"), None).await?;
        expect(page.locator(handles::TERMINAL_SCREEN))
            .to_be_visible()
            .await?;

        focus_terminal(page).await?;
        page.keyboard().type_text(&fixture_path, None).await?;
        terminal::expect_buffer_contains(page, &fixture_path).await?;

        pointer::hold_and_drag_terminal_cells(page, (1, 1), (path_columns, 1)).await?;
        page.locator(handles::TERMINAL_COPY_SELECTION)
            .click(None)
            .await?;
        expect(filter_has_text(
            &page.locator(handles::TOAST_BUTTON),
            "Terminal selection copied",
        ))
        .to_be_visible()
        .await?;

        page.locator(handles::TERMINAL_PICKER_NAVIGATION)
            .click(None)
            .await?;
        page.locator(handles::FILES_TAB_BUTTON).click(None).await?;
        get_button(page, "Search files").click(None).await?;
        let search = page.locator(handles::FILES_SEARCH_INPUT);
        expect(search.clone()).to_be_focused().await?;
        page.keyboard().press("Control+V", None).await?;
        expect(search.clone()).to_have_value(&fixture_path).await?;
        search.press("Enter", None).await?;

        expect(page.locator(handles::APP_BAR_TITLE))
            .to_have_text("Files")
            .await?;
        expect(page.locator(handles::FILES_TITLE))
            .to_be_visible()
            .await?;
        expect(page.locator(handles::APP_BAR_NAVIGATION))
            .to_have_count(0)
            .await?;
        expect(page.locator(handles::FILES_SOURCE_PREVIEW))
            .to_contain_text(FIXTURE_BODY.trim())
            .await?;
        errors.assert_silent()?;
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}
