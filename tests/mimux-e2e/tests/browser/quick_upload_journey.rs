use anyhow::{Context as _, Result};
use mimux_e2e::{
    app::{self, ProfileFileFilterSeed, ServerOptions, TrackedProjectSeed},
    browser::Engine,
    console,
    evidence::Recording,
    handles,
};
use playwright_rs::{
    expect,
    protocol::{FilePayload, GrantPermissionsOptions, Page},
};

use crate::support::{Spec, dialog, get_button, get_button_within, get_group};

async fn place_quick_upload(page: &Page, server: &app::ServerProcess) -> Result<()> {
    server.authorize(page).await?;
    page.goto(&server.origin(), None).await?;
    get_button(page, "Settings").click(None).await?;
    page.locator(handles::PROFILES_SETTINGS_ROW)
        .click(None)
        .await?;
    page.get_by_test_id(&handles::profile_row("work"))
        .click(None)
        .await?;
    page.locator(handles::PROFILE_COMMAND_PALETTE_ROW)
        .click(None)
        .await?;
    page.locator(handles::COMMAND_PALETTE_ADD_ENTRY)
        .click(None)
        .await?;
    page.get_by_test_id(&handles::terminal_action_option("quick_upload"))
        .click(None)
        .await?;
    page.locator(handles::COMMAND_PALETTE_SAVE)
        .click(None)
        .await?;
    expect(page.get_by_text("Saved command palette for \"work\"", true))
        .to_be_visible()
        .await?;
    Ok(())
}

async fn open_files_from_terminal(page: &Page) -> Result<()> {
    page.locator(handles::TERMINAL_PICKER_NAVIGATION)
        .click(None)
        .await?;
    page.locator(handles::FILES_TAB_BUTTON).click(None).await?;
    Ok(())
}

async fn upload_note(spec: &Spec, destination: &str, final_path: &str) -> Result<()> {
    let page = &spec.session.page;
    page.locator(handles::TERMINAL_COMMAND_PALETTE)
        .click(None)
        .await?;
    let upload = get_button_within(&get_group(page, "Command palette actions"), "Quick upload");
    expect(upload.clone()).to_be_enabled().await?;
    upload.click(None).await?;
    page.get_by_test_id("quick-upload-input")
        .set_input_files_payload(
            FilePayload::new(
                "note.md",
                "text/markdown",
                b"# Uploaded from Terminal\n".to_vec(),
            ),
            None,
        )
        .await?;
    expect(dialog(page)).to_be_visible().await?;
    expect(page.get_by_test_id("quick-upload-folder"))
        .to_have_text(destination)
        .await?;
    Recording::new(&spec.session, "quick_upload_confirmation")
        .finish(true)
        .await?;
    page.get_by_test_id("quick-upload-confirm")
        .click(None)
        .await?;
    expect(page.get_by_test_id("quick-upload-result"))
        .to_have_text(final_path)
        .await?;
    expect(get_button(page, "Copy path"))
        .to_be_visible()
        .await?;
    record_responsive(spec, "quick_upload_success").await?;
    Ok(())
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "the journey follows an upload from project selection through its resulting file preview"
)]
async fn quick_upload_uses_the_active_project_and_opens_its_uploads() -> Result<()> {
    let Some(spec) = Spec::start("quick_upload_journey").await? else {
        return Ok(());
    };
    let outcome = async {
        let workspace = tempfile::tempdir()?;
        let project = workspace.path().join("uploads-project");
        std::fs::create_dir(&project)?;
        let server = app::start(ServerOptions::tracked_profile(
            "work",
            vec![TrackedProjectSeed::new(
                &project,
                "UP",
                "uploads-project",
                "uploads_work",
            )],
            ProfileFileFilterSeed::ProfileProjects,
        )?)
        .await?;
        let page = &spec.session.page;
        let errors = console::capture_errors(page).await?;
        if Engine::from_env() == Engine::Chromium {
            spec.session
                .context
                .grant_permissions(
                    &["clipboard-read", "clipboard-write"],
                    GrantPermissionsOptions::default().origin(server.origin()),
                )
                .await?;
        }
        place_quick_upload(page, &server).await?;
        server.authorize(page).await?;
        page.goto(&server.origin(), None).await?;
        page.locator(handles::session_button("uploads_work"))
            .click(None)
            .await?;
        open_files_from_terminal(page).await?;
        page.locator(handles::file_row("uploads-project"))
            .click(None)
            .await?;
        get_button(page, "Upload file").click(None).await?;
        Recording::new(&spec.session, "files_upload_menu")
            .finish(true)
            .await?;
        get_button(page, "Open uploads folder").click(None).await?;
        expect(page.get_by_text("No uploads yet", true))
            .to_be_visible()
            .await?;
        page.reload(None).await?;
        expect(page.get_by_text("No uploads yet", true))
            .to_be_visible()
            .await?;
        page.locator(handles::TERMINAL_TAB_BUTTON)
            .click(None)
            .await?;
        page.locator(handles::session_button("uploads_work"))
            .click(None)
            .await?;
        let destination = project.join(".mimux/uploaded");
        let first = destination.join("note.md").to_string_lossy().into_owned();
        upload_note(&spec, &destination.to_string_lossy(), &first).await?;
        get_button(page, "Close").click(None).await?;
        let second = destination
            .join("note (1).md")
            .to_string_lossy()
            .into_owned();
        upload_note(&spec, &destination.to_string_lossy(), &second).await?;
        get_button(page, "Copy path").click(None).await?;
        expect(page.get_by_text("Path copied", true))
            .to_be_visible()
            .await?;
        expect(dialog(page)).to_be_hidden().await?;
        open_files_from_terminal(page).await?;
        expect(page.locator(handles::file_row("note.md")))
            .to_be_visible()
            .await?;
        expect(page.locator(handles::file_row("note (1).md")))
            .to_be_visible()
            .await?;
        page.reload(None).await?;
        expect(page.locator(handles::file_row("note (1).md")))
            .to_be_visible()
            .await?;
        Recording::new(&spec.session, "quick_upload_files")
            .finish(true)
            .await?;
        if Engine::from_env() == Engine::Chromium {
            get_button(page, "Search files").click(None).await?;
            expect(page.locator(handles::FILES_SEARCH_INPUT))
                .to_be_focused()
                .await?;
            page.keyboard().press("Control+V", None).await?;
            expect(page.locator(handles::FILES_SEARCH_INPUT))
                .to_have_value(&second)
                .await?;
            page.locator(handles::FILES_SEARCH_CLOSE)
                .click(None)
                .await?;
        }
        page.locator(handles::file_row("note (1).md"))
            .click(None)
            .await?;
        expect(page.locator(handles::FILES_SOURCE_PREVIEW))
            .to_contain_text("Uploaded from Terminal")
            .await?;
        errors.assert_silent()
    }
    .await
    .with_context(|| format!("quick upload URL: {}", spec.session.page.url()));
    spec.finish(outcome).await
}

async fn select_file_from_menu(page: &Page, action: &str) -> Result<()> {
    get_button(page, "Enviar arquivo").click(None).await?;
    get_button(page, action).click(None).await?;
    page.locator(handles::FILES_UPLOAD_INPUT)
        .set_input_files_payload(
            FilePayload::new(
                "a-long-uploaded-file-name-for-a-narrow-phone-screen.md",
                "text/markdown",
                b"# From the upload menu\n".to_vec(),
            ),
            None,
        )
        .await?;
    expect(dialog(page)).to_be_visible().await?;
    Ok(())
}

#[tokio::test]
async fn files_upload_menu_selects_destinations_and_supports_dismissal() -> Result<()> {
    let Some(spec) = Spec::start_with("files_upload_menu_journey", |options| {
        options.locale("pt-BR".to_owned())
    })
    .await?
    else {
        return Ok(());
    };
    let outcome = async {
        let workspace = tempfile::tempdir()?;
        let project = workspace
            .path()
            .join("uploads-project-with-a-long-folder-name");
        std::fs::create_dir(&project)?;
        let server = app::start(ServerOptions::tracked_profile(
            "work",
            vec![TrackedProjectSeed::new(
                &project,
                "UP",
                "uploads-project",
                "uploads_work",
            )],
            ProfileFileFilterSeed::ProfileProjects,
        )?)
        .await?;
        let page = &spec.session.page;
        let errors = console::capture_errors(page).await?;
        server.authorize(page).await?;
        page.goto(&server.origin(), None).await?;
        page.locator(handles::FILES_TAB_BUTTON).click(None).await?;
        page.locator(handles::file_row("uploads-project-with-a-long-folder-name"))
            .click(None)
            .await?;
        get_button(page, "Enviar arquivo").click(None).await?;
        expect(get_button(page, "Enviar para a pasta de uploads"))
            .to_be_enabled()
            .await?;
        record_responsive(&spec, "files_upload_menu_pt").await?;
        page.keyboard().press("Escape", None).await?;
        expect(page.get_by_test_id("files-upload-menu"))
            .to_be_hidden()
            .await?;
        expect(page.locator(handles::FILES_UPLOAD_BUTTON))
            .to_be_focused()
            .await?;
        page.set_viewport_size(mimux_e2e::browser::PHONE_VIEWPORT)
            .await?;

        select_file_from_menu(page, "Enviar para a pasta atual").await?;
        expect(page.locator(handles::FILES_UPLOAD_FOLDER))
            .to_have_text(&project.to_string_lossy())
            .await?;
        get_button_within(&dialog(page), "Fechar")
            .click(None)
            .await?;
        expect(dialog(page)).to_be_hidden().await?;
        expect(page.locator(handles::FILES_UPLOAD_BUTTON))
            .to_be_focused()
            .await?;
        select_file_from_menu(page, "Enviar para a pasta de uploads").await?;
        let destination = project.join(".mimux/uploaded");
        expect(page.locator(handles::FILES_UPLOAD_FOLDER))
            .to_have_text(&destination.to_string_lossy())
            .await?;
        record_responsive(&spec, "files_upload_confirmation_pt").await?;
        page.keyboard().press("Escape", None).await?;
        expect(dialog(page)).to_be_hidden().await?;
        assert!(
            !destination.exists(),
            "dismissal must not create the upload folder"
        );
        page.set_viewport_size(mimux_e2e::browser::PHONE_VIEWPORT)
            .await?;
        select_file_from_menu(page, "Enviar para a pasta de uploads").await?;
        page.locator(handles::FILES_UPLOAD_CONFIRM)
            .click(None)
            .await?;
        expect(dialog(page)).to_be_hidden().await?;
        get_button(page, "Enviar arquivo").click(None).await?;
        get_button(page, "Abrir pasta de uploads")
            .click(None)
            .await?;
        page.locator(handles::file_row(
            "a-long-uploaded-file-name-for-a-narrow-phone-screen.md",
        ))
        .click(None)
        .await?;
        expect(page.locator(handles::FILES_SOURCE_PREVIEW))
            .to_contain_text("From the upload menu")
            .await?;
        errors.assert_silent()
    }
    .await;
    spec.finish(outcome).await
}

async fn record_responsive(spec: &Spec, name: &str) -> Result<()> {
    Recording::new(&spec.session, &format!("{name}_phone"))
        .finish(true)
        .await?;
    spec.session
        .page
        .set_viewport_size(playwright_rs::protocol::Viewport {
            width: 1280,
            height: 900,
        })
        .await?;
    Recording::new(&spec.session, &format!("{name}_desktop"))
        .finish(true)
        .await?;
    spec.session
        .page
        .set_viewport_size(mimux_e2e::browser::PHONE_VIEWPORT)
        .await?;
    Ok(())
}
