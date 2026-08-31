//! Managed-project catalog creation, editing, availability, and deletion.

use anyhow::{Context, Result};
use mimux_client::{MimuxClient, request};
use mimux_e2e::{
    app::{self, ServerOptions},
    handles,
};
use mimux_wire::v1::{AddProfileProjectsRequest, CreateProfileRequest};
use playwright_rs::{expect, protocol::Page};

use crate::support::{Spec, dialog, get_button, get_button_within};

async fn open_settings(page: &Page, server: &app::ServerProcess) -> Result<()> {
    page.goto(&server.origin(), None).await?;
    get_button(page, "Settings").click(None).await?;
    Ok(())
}

async fn open_projects_from_settings(page: &Page) -> Result<()> {
    page.locator(handles::PROJECTS_SETTINGS_ROW)
        .click(None)
        .await?;
    expect(page.locator(handles::APP_BAR_TITLE))
        .to_have_text("Projects")
        .await?;
    Ok(())
}

async fn return_to_settings(page: &Page) -> Result<()> {
    page.locator(handles::APP_BAR_NAVIGATION)
        .click(None)
        .await?;
    expect(page.locator(handles::APP_BAR_TITLE))
        .to_have_text("Settings")
        .await?;
    Ok(())
}

async fn seed_profile_membership(server: &app::ServerProcess) -> Result<()> {
    let client = MimuxClient::connect(server.origin())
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

async fn profile_project_count(page: &Page, expected: &str) -> Result<()> {
    page.locator(handles::PROFILES_SETTINGS_ROW)
        .click(None)
        .await?;
    let profile = page.get_by_test_id(&handles::profile_row("work"));
    expect(profile.clone()).to_be_visible().await?;
    expect(profile.get_by_text(expected, true))
        .to_be_visible()
        .await?;
    Ok(())
}

async fn return_from_profiles_to_settings(page: &Page) -> Result<()> {
    page.locator(handles::APP_BAR_NAVIGATION)
        .click(None)
        .await?;
    expect(page.locator(handles::APP_BAR_TITLE))
        .to_have_text("Settings")
        .await?;
    Ok(())
}

async fn expect_required_project_fields(page: &Page) -> Result<()> {
    for label in [
        "Project ID",
        "Display name",
        "Directory",
        "Multiplexer session name",
    ] {
        expect(page.get_by_label(label, true))
            .to_have_attribute("aria-invalid", "true")
            .await?;
    }
    Ok(())
}

/// A user can maintain the catalog while profile views follow project availability.
#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "the journey keeps one catalog-management goal and its profile reconciliation together"
)]
async fn project_catalog_management_reconciles_profile_views() -> Result<()> {
    let Some(spec) = Spec::start("project_management_journey").await? else {
        return Ok(());
    };

    let outcome = async {
        let workspace = tempfile::tempdir()?;
        let project_directory = workspace.path().join("mimux");
        let updated_directory = workspace.path().join("mimux-phone");
        std::fs::create_dir(&project_directory)?;
        std::fs::create_dir(&updated_directory)?;
        let server = app::start(ServerOptions {
            home: Some(workspace.path().to_path_buf()),
            ..ServerOptions::default()
        })
        .await?;
        let page = &spec.session.page;

        open_settings(page, &server).await?;
        open_projects_from_settings(page).await?;
        get_button(page, "New project").click(None).await?;

        let create = get_button(page, "Create project");
        expect(create.clone()).to_be_enabled().await?;
        create.click(None).await?;
        expect_required_project_fields(page).await?;
        expect(create.clone()).to_be_enabled().await?;

        page.get_by_label("Project ID", true)
            .fill("mx", None)
            .await?;
        page.get_by_label("Display name", true)
            .fill("Mimux Browser", None)
            .await?;
        page.get_by_label("Multiplexer session name", true)
            .fill("mimux-work", None)
            .await?;

        page.locator(handles::PROJECT_FOLDER_PICKER)
            .click(None)
            .await?;
        let picker = dialog(page);
        picker.get_by_label("tmp", true).click(None).await?;
        let workspace_name = workspace
            .path()
            .file_name()
            .and_then(|name| name.to_str())
            .context("temporary workspace has no UTF-8 name")?;
        picker
            .get_by_label(workspace_name, true)
            .click(None)
            .await?;
        picker.get_by_label("mimux", true).click(None).await?;
        get_button_within(&picker, "Choose this folder")
            .click(None)
            .await?;
        expect(page.get_by_label("Directory", true))
            .to_have_value(&project_directory.to_string_lossy())
            .await?;

        create.click(None).await?;

        expect(page.get_by_text("Created project \"MX\"", true))
            .to_be_visible()
            .await?;
        expect(page.locator(handles::APP_BAR_TITLE))
            .to_have_text("MX")
            .await?;
        expect(page.get_by_label("Project ID", true))
            .to_be_disabled()
            .await?;
        expect(page.get_by_text("Existing tmux sessions stay unchanged.", true))
            .to_be_visible()
            .await?;

        page.get_by_label("Display name", true)
            .fill("Mimux Phone", None)
            .await?;
        page.get_by_label("Directory", true)
            .fill(&updated_directory.to_string_lossy(), None)
            .await?;
        page.get_by_label("Multiplexer session name", true)
            .fill("mimux-phone", None)
            .await?;
        get_button(page, "Save changes").click(None).await?;
        expect(page.get_by_text("Updated project \"MX\"", true))
            .to_be_visible()
            .await?;

        seed_profile_membership(&server).await?;
        get_button(page, "Disable project").click(None).await?;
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
        expect(get_button(page, "Enable project"))
            .to_be_visible()
            .await?;

        page.locator(handles::APP_BAR_NAVIGATION)
            .click(None)
            .await?;
        return_to_settings(page).await?;
        profile_project_count(page, "0 projects").await?;
        return_from_profiles_to_settings(page).await?;

        open_projects_from_settings(page).await?;
        page.get_by_label("Open MX settings", true)
            .click(None)
            .await?;
        get_button(page, "Enable project").click(None).await?;
        expect(page.get_by_text("Enabled project \"MX\"", true))
            .to_be_visible()
            .await?;

        page.locator(handles::APP_BAR_NAVIGATION)
            .click(None)
            .await?;
        return_to_settings(page).await?;
        profile_project_count(page, "1 project").await?;
        return_from_profiles_to_settings(page).await?;

        open_projects_from_settings(page).await?;
        page.get_by_label("Open MX settings", true)
            .click(None)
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
        expect(page.get_by_text("No projects yet.", true))
            .to_be_visible()
            .await?;

        return_to_settings(page).await?;
        profile_project_count(page, "0 projects").await?;
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}
