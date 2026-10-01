//! Managed-project catalog creation, editing, pause/resume, and deletion.

use anyhow::{Context, Result};
use mimux_client::request;
use mimux_e2e::{
    app::{self, ServerOptions, TrackedProjectSeed},
    handles,
    spec::Spec,
};
use mimux_wire::pb::{AddProfileProjectsRequest, CreateProfileRequest};
use playwright_rs::{
    expect, expect_page,
    protocol::{AriaRole, GetByRoleOptions, Page, SelectOption},
};

use crate::support::{dialog, filter_has_text, get_button, get_button_within};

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
    expected: usize,
) -> Result<()> {
    page.goto(&server.origin(), None).await?;
    page.locator(handles::TERMINAL_PROFILE_SWITCHER)
        .click(None)
        .await?;
    let profiles = page.get_by_role(
        AriaRole::Radiogroup,
        Some(GetByRoleOptions::default().name("Profiles").exact(true)),
    );
    expect(filter_has_text(&profiles.locator("label"), "work"))
        .to_have_attribute("data-project-count", &expected.to_string())
        .await?;
    Ok(())
}

async fn cancel_then_confirm_session_warnings(page: &Page) -> Result<()> {
    let save_project = get_button(page, "Save changes");
    save_project.click(None).await?;
    let confirmation = page.get_by_role(AriaRole::Alertdialog, None);
    expect(confirmation.clone()).to_be_visible().await?;
    get_button_within(&confirmation, "Close")
        .click(None)
        .await?;
    expect(confirmation.clone()).not().to_be_visible().await?;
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
        page.goto(&server.origin(), None).await?;
        page.locator(handles::PROJECTS_SETTINGS_ROW)
            .click(None)
            .await?;
        page.get_by_test_id(&handles::project_row("MX"))
            .click(None)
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
        expect(picker.get_by_label("Selected folder path", true))
            .to_have_value(&project_directory.to_string_lossy())
            .await?;
        let folder_search = picker.get_by_label("Folder path", true);
        folder_search
            .fill(&updated_directory.to_string_lossy(), None)
            .await?;
        folder_search.press("Enter", None).await?;
        expect(picker.get_by_label("Selected folder path", true))
            .to_have_value(&updated_directory.to_string_lossy())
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
        page.get_by_label("Multiplexer session name", true)
            .fill("mimux-phone", None)
            .await?;
        page.get_by_text("Hide files ignored by Git", true)
            .click(None)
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
        expect(save_project.clone()).to_be_disabled().await?;
        // A disabled save is also pending; the reload below must not cancel it.
        expect(save_project)
            .to_have_attribute("aria-busy", "false")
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

        page.get_by_label("Section", true)
            .select_option(SelectOption::Value("appearance".into()), None)
            .await?;
        let save_appearance = get_button(page, "Save appearance");
        expect(save_appearance.clone()).to_be_disabled().await?;
        get_button(page, "Change icon").click(None).await?;
        page.locator(handles::PROJECT_ICON_SEARCH)
            .fill("gamepad", None)
            .await?;
        page.get_by_test_id(&handles::project_icon_option("gamepad-2"))
            .click(None)
            .await?;
        expect(save_appearance.clone()).to_be_enabled().await?;
        save_appearance.click(None).await?;
        expect(save_appearance.clone()).to_be_disabled().await?;
        expect(save_appearance)
            .to_have_attribute("aria-busy", "false")
            .await?;
        page.reload(None).await?;
        page.get_by_label("Section", true)
            .select_option(SelectOption::Value("appearance".into()), None)
            .await?;
        get_button(page, "Change icon").click(None).await?;
        page.locator(handles::PROJECT_ICON_SEARCH)
            .fill("gamepad", None)
            .await?;
        expect(page.get_by_test_id(&handles::project_icon_option("gamepad-2")))
            .to_have_attribute("aria-pressed", "true")
            .await?;
        get_button_within(&dialog(page), "Close")
            .click(None)
            .await?;
        page.get_by_label("Section", true)
            .select_option(SelectOption::Value("details".into()), None)
            .await?;
        expect(page.get_by_label("Display name", true))
            .to_have_value("Mimux Phone")
            .await?;

        let active_project = page.get_by_label("Active", true);
        expect(active_project.clone()).to_be_checked().await?;
        active_project.click(None).await?;
        let pause_confirmation = dialog(page);
        expect(pause_confirmation.clone()).to_be_visible().await?;
        get_button_within(&pause_confirmation, "Pause project")
            .click(None)
            .await?;
        expect(page.get_by_label("Active", true))
            .not()
            .to_be_checked()
            .await?;

        profile_project_count(page, server, 0).await?;

        page.goto(&server.url("/settings/projects/MX"), None)
            .await?;
        page.get_by_label("Active", true).click(None).await?;
        expect(page.get_by_label("Active", true))
            .to_be_checked()
            .await?;

        profile_project_count(page, server, 1).await?;

        page.goto(&server.url("/settings/projects/MX"), None)
            .await?;
        get_button(page, "Delete project").click(None).await?;
        let delete_confirmation = dialog(page);
        expect(delete_confirmation.clone()).to_be_visible().await?;
        get_button_within(&delete_confirmation, "Delete")
            .click(None)
            .await?;
        expect_page(page).to_have_url(&server.url("/")).await?;

        profile_project_count(page, server, 0).await?;
        Ok(())
    })
    .await;

    spec.finish(outcome).await
}
