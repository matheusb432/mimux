use anyhow::{Context as _, Result};
use mimux_e2e::{
    app::{self, ProfileFileFilterSeed, ServerOptions, TrackedProjectSeed},
    browser::Engine,
    console,
    evidence::Recording,
    handles,
    spec::Spec,
};
use playwright_rs::{
    expect,
    protocol::{AriaRole, FilePayload, GetByRoleOptions, GrantPermissionsOptions, Page},
};

use crate::support::{dialog, get_button, get_button_within, get_group};

async fn place_quick_upload(page: &Page, server: &app::ServerProcess) -> Result<()> {
    crate::support::name_default_terminal_setups(server, "work").await?;
    crate::support::open_layout_workspace(page, server).await?;
    crate::support::get_tab(page, "Menu").click(None).await?;
    page.locator(handles::COMMAND_PALETTE_ADD_ENTRY)
        .click(None)
        .await?;
    get_button_within(&dialog(page), "Quick upload")
        .click(None)
        .await?;
    let save = page.locator(handles::COMMAND_PALETTE_SAVE);
    save.click(None).await?;
    expect(save.clone()).to_be_disabled().await?;
    expect(save).to_have_attribute("aria-busy", "false").await?;
    Ok(())
}

async fn open_files_from_terminal(page: &Page) -> Result<()> {
    mimux_e2e::terminal::open_controls(page).await?;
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
    Recording::new(spec.session.engine, "quick_upload_palette")?
        .finish(page, true)
        .await?;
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
    expect(
        page.get_by_role(
            AriaRole::Alertdialog,
            Some(
                GetByRoleOptions::default()
                    .name("Upload this file?")
                    .exact(true),
            ),
        ),
    )
    .to_be_visible()
    .await?;
    expect(page.get_by_test_id("quick-upload-folder"))
        .to_have_text(destination)
        .await?;
    Recording::new(spec.session.engine, "quick_upload_confirmation")?
        .finish(page, true)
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

    Ok(())
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "the journey follows an upload from project selection through its resulting file preview"
)]
async fn quick_upload_uses_the_active_project_and_opens_its_uploads() -> Result<()> {
    let workspace = tempfile::tempdir()?;
    let project = workspace.path().join("uploads-project");
    std::fs::create_dir(&project)?;
    let server_options = ServerOptions::tracked_profile(
        "work",
        vec![TrackedProjectSeed::new(
            &project,
            "UP",
            "uploads-project",
            "uploads_work",
        )],
        ProfileFileFilterSeed::ProfileProjects,
    )?;
    let spec = Spec::start("quick_upload_journey", server_options).await?;
    let outcome = async {
        let server = &spec.server;
        let page = &spec.session.page;
        let errors = console::capture_errors(page).await?;
        if spec.session.engine == Engine::Chromium {
            spec.session
                .context
                .grant_permissions(
                    &["clipboard-read", "clipboard-write"],
                    GrantPermissionsOptions::default().origin(server.origin()),
                )
                .await?;
        }
        place_quick_upload(page, server).await?;
        server.authorize(page).await?;
        page.goto(&server.origin(), None).await?;
        page.locator(handles::session_button("uploads_work"))
            .click(None)
            .await?;
        open_files_from_terminal(page).await?;
        page.locator(handles::file_row("uploads-project"))
            .click(None)
            .await?;
        page.locator(handles::FILES_UPLOAD_BUTTON)
            .click(None)
            .await?;
        get_button(page, "Open uploads folder").click(None).await?;
        expect(page.locator(handles::FILES_EMPTY_DIRECTORY))
            .to_be_visible()
            .await?;
        page.reload(None).await?;
        expect(page.locator(handles::FILES_EMPTY_DIRECTORY))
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
        expect(page.locator(handles::toast("success")))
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
        if spec.session.engine == Engine::Chromium {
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
        expect(page.locator(handles::FILES_MARKDOWN_PREVIEW))
            .to_contain_text("Uploaded from Terminal")
            .await?;
        errors.assert_silent()
    }
    .await
    .with_context(|| format!("quick upload URL: {}", spec.session.page.url()));
    spec.finish(outcome).await
}
