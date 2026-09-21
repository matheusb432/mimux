//! Managed-project catalog creation, editing, availability, and deletion.

use anyhow::{Context, Result};
use mimux_client::request;
use mimux_e2e::{
    app::{self, ServerOptions, TrackedProjectSeed},
    handles,
    spec::Spec,
};
use mimux_wire::pb::{AddProfileProjectsRequest, CreateProfileRequest};
use playwright_rs::{
    expect,
    protocol::{AriaRole, Page, SelectOption},
};

use crate::support::{dialog, get_button, get_button_within};

async fn seed_profile_membership(server: &app::ServerProcess) -> Result<()> {
    let client = server
        .client()
        .await
        .context("connecting the project-management fixture client")?;
    let profile_id = client
        .profiles()
        .create_profile(request(CreateProfileRequest {
            profile_name: "work".to_owned(),
        }))
        .await
        .context("creating the project-management profile")?
        .into_inner()
        .profile_id;
    client
        .profiles()
        .add_profile_projects(request(AddProfileProjectsRequest {
            profile_id,
            project_ids: vec!["MX".to_owned()],
        }))
        .await
        .context("adding the managed project to the profile")?;
    Ok(())
}

async fn profile_project_count(
    page: &Page,
    server: &app::ServerProcess,
    expected: &str,
) -> Result<()> {
    page.goto(&server.url("/settings/profiles"), None).await?;
    let profile = page.get_by_test_id(&handles::profile_row("work"));
    expect(profile.get_by_text(expected, true))
        .to_be_visible()
        .await?;
    Ok(())
}

async fn cancel_then_confirm_session_warnings(page: &Page) -> Result<()> {
    let save_project = get_button(page, "Save changes");
    save_project.click(None).await?;
    let confirmation = page.get_by_role(AriaRole::Alertdialog, None);
    expect(confirmation.get_by_text("Save project changes?", true))
        .to_be_visible()
        .await?;
    expect(confirmation.get_by_text("Session \"mimux-work\" will not be renamed.", true))
        .to_be_visible()
        .await?;
    expect(confirmation.get_by_text("Existing sessions keep their directory.", true))
        .to_be_visible()
        .await?;
    get_button_within(&confirmation, "Close")
        .click(None)
        .await?;
    expect(confirmation.clone()).not().to_be_visible().await?;
    expect(page.get_by_text("Unsaved", true))
        .to_be_visible()
        .await?;
    expect(page.get_by_label("Multiplexer session name", true))
        .to_have_value("mimux-phone")
        .await?;
    expect(save_project.clone()).to_be_enabled().await?;
    save_project.click(None).await?;
    get_button_within(&confirmation, "Confirm changes")
        .click(None)
        .await?;
    Ok(())
}

/// A user can maintain the catalog while profile views follow project availability.
#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "the journey keeps one catalog-management goal and its profile reconciliation together"
)]
async fn project_edits_and_availability_reconcile_profile_views() -> Result<()> {
    let workspace = tempfile::tempdir()?;
    let project_directory = workspace.path().join("mimux");
    let updated_directory = workspace.path().join("mimux-phone");
    std::fs::create_dir(&project_directory)?;
    std::fs::create_dir(&updated_directory)?;
    let server_options = ServerOptions {
        home: Some(workspace.path().to_path_buf()),
        ..ServerOptions::tracked_projects(vec![TrackedProjectSeed::new(
            &project_directory,
            "MX",
            "Mimux Browser",
            "mimux-work",
        )])?
    };
    let spec = Spec::start("project_management_journey", server_options).await?;
    let outcome = Box::pin(async {
        let server = &spec.server;
        seed_profile_membership(server).await?;
        let page = &spec.session.page;
        server.authorize(page).await?;
        page.goto(&server.url("/settings/projects/MX"), None)
            .await?;
        expect(page.get_by_label("Project ID", true))
            .to_be_disabled()
            .await?;
        expect(page.get_by_label("Hide files ignored by Git", true))
            .to_be_checked()
            .await?;
        let save_project = get_button(page, "Save changes");
        expect(save_project.clone()).to_be_disabled().await?;

        page.get_by_label("Display name", true)
            .fill("Mimux Phone", None)
            .await?;
        page.locator(handles::PROJECT_FOLDER_PICKER)
            .click(None)
            .await?;
        let picker = dialog(page);
        expect(picker.get_by_text("This folder has no child directories.", true))
            .to_be_visible()
            .await?;
        get_button_within(&picker, "Search folders")
            .click(None)
            .await?;
        let folder_search = picker.get_by_role(AriaRole::Searchbox, None);
        folder_search
            .fill(&updated_directory.to_string_lossy(), None)
            .await?;
        folder_search.press("Enter", None).await?;
        expect(picker.get_by_text("This folder has no child directories.", true))
            .to_be_visible()
            .await?;
        get_button_within(&picker, "Choose this folder")
            .click(None)
            .await?;
        expect(picker).not().to_be_visible().await?;
        expect(page.get_by_label("Directory", true))
            .to_have_value(&updated_directory.to_string_lossy())
            .await?;
        expect(page.get_by_label("Display name", true))
            .to_have_value("Mimux Phone")
            .await?;
        expect(page.get_by_label("Multiplexer session name", true))
            .to_have_value("mimux-work")
            .await?;
        expect(page.get_by_text(
            "Suggested values were inferred from selected directory.",
            true,
        ))
        .not()
        .to_be_visible()
        .await?;
        page.get_by_label("Multiplexer session name", true)
            .fill("mimux-phone", None)
            .await?;
        page.get_by_text("Hide files ignored by Git", true)
            .click(None)
            .await?;
        expect(page.get_by_text("Unsaved", true))
            .to_be_visible()
            .await?;
        let upload_folder = workspace.path().join("external-uploads");
        page.get_by_label("Upload folder", true)
            .select_option(SelectOption::Value("absolute".to_owned()), None)
            .await?;
        page.get_by_label("Upload folder path", true)
            .fill(&upload_folder.to_string_lossy(), None)
            .await?;
        expect(save_project.clone()).to_be_enabled().await?;
        cancel_then_confirm_session_warnings(page).await?;
        expect(page.get_by_text("Updated project \"MX\"", true))
            .to_be_visible()
            .await?;
        expect(get_button(page, "Save changes"))
            .to_be_disabled()
            .await?;
        expect(page.get_by_label("Hide files ignored by Git", true))
            .not()
            .to_be_checked()
            .await?;

        page.reload(None).await?;
        expect(page.get_by_label("Upload folder", true))
            .to_have_value("absolute")
            .await?;
        expect(page.get_by_label("Upload folder path", true))
            .to_have_value(&upload_folder.to_string_lossy())
            .await?;
        assert!(!upload_folder.exists());
        page.get_by_label("Upload folder path", true)
            .scroll_into_view_if_needed()
            .await?;

        get_button(page, "Appearance").click(None).await?;
        let save_appearance = get_button(page, "Save appearance");
        expect(save_appearance.clone()).to_be_disabled().await?;
        page.locator(handles::PROJECT_ICON_SEARCH)
            .fill("gamepad", None)
            .await?;
        page.get_by_test_id(&handles::project_icon_option("gamepad-2"))
            .click(None)
            .await?;
        expect(page.get_by_text("Unsaved", true))
            .to_be_visible()
            .await?;
        expect(save_appearance.clone()).to_be_enabled().await?;
        save_appearance.click(None).await?;
        expect(page.get_by_text("Updated appearance for \"MX\"", true))
            .to_be_visible()
            .await?;
        expect(get_button(page, "Save appearance"))
            .to_be_disabled()
            .await?;
        get_button(page, "Details").click(None).await?;
        expect(page.get_by_label("Display name", true))
            .to_have_value("Mimux Phone")
            .await?;

        let active_project = page.get_by_label("Active", true);
        expect(active_project.clone()).to_be_checked().await?;
        active_project.click(None).await?;
        let disable_confirmation = dialog(page);
        expect(disable_confirmation.get_by_text("re-enabling appends it to each profile", false))
            .to_be_visible()
            .await?;
        get_button_within(&disable_confirmation, "Disable project")
            .click(None)
            .await?;
        expect(page.get_by_text("Disabled project \"MX\"", true))
            .to_be_visible()
            .await?;
        expect(page.get_by_label("Active", true))
            .not()
            .to_be_checked()
            .await?;

        profile_project_count(page, server, "0 projects").await?;

        page.goto(&server.url("/settings/projects/MX"), None)
            .await?;
        page.get_by_label("Active", true).click(None).await?;
        expect(page.get_by_text("Enabled project \"MX\"", true))
            .to_be_visible()
            .await?;

        profile_project_count(page, server, "1 project").await?;

        page.goto(&server.url("/settings/projects/MX"), None)
            .await?;
        get_button(page, "Delete project").click(None).await?;
        let delete_confirmation = dialog(page);
        expect(delete_confirmation.get_by_text("Existing tmux sessions are not cleaned up", false))
            .to_be_visible()
            .await?;
        get_button_within(&delete_confirmation, "Delete")
            .click(None)
            .await?;
        expect(page.get_by_text("Deleted project \"MX\"", true))
            .to_be_visible()
            .await?;
        expect(page.get_by_text("Add your first project to start working.", true))
            .to_be_visible()
            .await?;

        profile_project_count(page, server, "0 projects").await?;
        Ok(())
    })
    .await;

    spec.finish(outcome).await
}
