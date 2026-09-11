//! Managed-project catalog creation, editing, availability, and deletion.

use anyhow::{Context, Result};
use mimux_client::request;
use mimux_e2e::{
    app::{self, ServerOptions},
    evidence::Recording,
    handles,
};
use mimux_wire::pb::{AddProfileProjectsRequest, CreateProfileRequest};
use playwright_rs::{
    expect,
    protocol::{AriaRole, Page, SelectOption},
};

use crate::support::{Spec, dialog, get_button, get_button_within};

async fn open_settings(page: &Page, server: &app::ServerProcess) -> Result<()> {
    server.authorize(page).await?;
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
    for label in ["Project ID", "Display name", "Multiplexer session name"] {
        expect(page.get_by_label(label, true))
            .to_have_attribute("aria-invalid", "true")
            .await?;
    }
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
async fn project_catalog_management_reconciles_profile_views() -> Result<()> {
    let Some(spec) = Spec::start("project_management_journey").await? else {
        return Ok(());
    };

    let outcome = Box::pin(async {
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

        let gitignore_setting = page.get_by_label("Hide files ignored by Git", true);
        expect(gitignore_setting.clone()).to_be_checked().await?;

        let create = get_button(page, "Create project");
        expect(create.clone()).to_be_disabled().await?;
        for label in [
            "Project ID",
            "Display name",
            "Multiplexer session name",
            "Hide files ignored by Git",
        ] {
            expect(page.get_by_label(label, true))
                .to_be_disabled()
                .await?;
        }
        page.locator(handles::PROJECT_FOLDER_PICKER)
            .click(None)
            .await?;
        let picker = dialog(page);
        expect(picker.get_by_label("mimux", true))
            .to_be_visible()
            .await?;
        get_button_within(&picker, "Search folders")
            .click(None)
            .await?;
        let folder_search = picker.get_by_role(AriaRole::Searchbox, None);
        folder_search.fill("missing-folder", None).await?;
        expect(picker.get_by_text("No folders match your search.", true))
            .to_be_visible()
            .await?;
        folder_search.fill("phone", None).await?;
        expect(picker.get_by_label("mimux", true))
            .not()
            .to_be_visible()
            .await?;
        expect(picker.get_by_label("mimux-phone", true))
            .to_be_visible()
            .await?;
        folder_search
            .fill(&project_directory.to_string_lossy(), None)
            .await?;
        folder_search.press("Enter", None).await?;
        expect(picker.get_by_text("This folder has no child directories.", true))
            .to_be_visible()
            .await?;
        get_button_within(&picker, "Choose this folder")
            .click(None)
            .await?;
        expect(page.get_by_label("Directory", true))
            .to_have_value(&project_directory.to_string_lossy())
            .await?;
        expect(page.get_by_label("Upload folder path", true))
            .to_have_value(".mimux/uploaded")
            .await?;
        expect(page.get_by_label("Upload folder", true))
            .to_have_value("relative")
            .await?;
        expect(page.get_by_label("Display name", true))
            .to_have_value("mimux")
            .await?;
        expect(page.get_by_label("Project ID", true))
            .to_have_value("MMXI")
            .await?;
        expect(page.get_by_label("Multiplexer session name", true))
            .to_have_value("mmxi")
            .await?;
        expect(page.locator(handles::PROJECT_FOLDER_PICKER))
            .to_be_focused()
            .await?;
        page.get_by_text(
            "Suggested values were inferred from selected directory.",
            true,
        )
        .click(None)
        .await?;

        for label in ["Project ID", "Display name", "Multiplexer session name"] {
            page.get_by_label(label, true).fill("", None).await?;
        }
        create.click(None).await?;
        expect_required_project_fields(page).await?;
        page.get_by_label("Project ID", true)
            .fill("mx", None)
            .await?;
        expect(page.get_by_label("Multiplexer session name", true))
            .to_have_value("mx")
            .await?;
        page.get_by_label("Display name", true)
            .fill("Mimux Browser", None)
            .await?;
        page.get_by_label("Multiplexer session name", true)
            .fill("mimux-work", None)
            .await?;

        create.click(None).await?;

        expect(page.get_by_text("Created project \"MX\"", true))
            .to_be_visible()
            .await?;
        expect(page.locator(handles::APP_BAR_TITLE))
            .to_have_text("Projects")
            .await?;
        expect(page.get_by_test_id(&handles::project_row("MX")))
            .to_be_visible()
            .await?;
        expect(
            page.get_by_test_id(&handles::project_row("MX"))
                .get_by_text(&project_directory.to_string_lossy(), true),
        )
        .not()
        .to_be_visible()
        .await?;

        get_button(page, "Search projects").click(None).await?;
        let project_search = page.get_by_label("Filter projects", true);
        project_search.fill("missing", None).await?;
        expect(page.get_by_text("No projects match your search.", true))
            .to_be_visible()
            .await?;
        project_search.fill("browser", None).await?;
        expect(page.get_by_test_id(&handles::project_row("MX")))
            .to_be_visible()
            .await?;
        get_button(page, "Close project search").click(None).await?;

        let project_row = page.get_by_test_id(&handles::project_row("MX"));
        expect(project_row.clone())
            .to_have_attribute("type", "button")
            .await?;
        expect(project_row.locator("button"))
            .to_have_count(0)
            .await?;
        project_row.click(None).await?;
        expect(page.locator(handles::APP_BAR_TITLE))
            .to_have_text("MX")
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
        Recording::new(&spec.session, "project_upload_settings")
            .finish(true)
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

        seed_profile_membership(&server).await?;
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
        page.get_by_label("Active", true).click(None).await?;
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
    })
    .await;

    spec.finish(outcome).await
}

#[tokio::test]
async fn project_creation_suggests_values_in_portuguese_after_confirming_a_folder() -> Result<()> {
    let Some(spec) = Spec::start_with("project_creation_portuguese", |options| {
        options.locale("pt-BR".to_owned())
    })
    .await?
    else {
        return Ok(());
    };
    let outcome = async {
        let workspace = tempfile::tempdir()?;
        std::fs::create_dir(workspace.path().join("my-project"))?;
        let server = app::start(ServerOptions {
            home: Some(workspace.path().to_path_buf()),
            ..ServerOptions::default()
        })
        .await?;
        let page = &spec.session.page;
        server.authorize(page).await?;
        page.goto(&server.origin(), None).await?;
        get_button(page, "Configurações").click(None).await?;
        page.locator(handles::PROJECTS_SETTINGS_ROW)
            .click(None)
            .await?;
        get_button(page, "Novo projeto").click(None).await?;
        page.locator(handles::PROJECT_FOLDER_PICKER)
            .click(None)
            .await?;
        let picker = dialog(page);
        picker.get_by_label("my-project", true).click(None).await?;
        expect(picker.get_by_text("Esta pasta não possui diretórios filhos.", true))
            .to_be_visible()
            .await?;
        get_button_within(&picker, "Fechar").click(None).await?;
        expect(page.get_by_label("Diretório", true))
            .to_have_value("")
            .await?;
        expect(page.get_by_label("Nome de exibição", true))
            .to_be_disabled()
            .await?;
        page.locator(handles::PROJECT_FOLDER_PICKER)
            .click(None)
            .await?;
        picker.get_by_label("my-project", true).click(None).await?;
        expect(picker.get_by_text("Esta pasta não possui diretórios filhos.", true))
            .to_be_visible()
            .await?;
        get_button_within(&picker, "Escolher esta pasta")
            .click(None)
            .await?;
        expect(page.get_by_label("Nome de exibição", true))
            .to_have_value("my-project")
            .await?;
        expect(page.get_by_label("ID do projeto", true))
            .to_have_value("MPRJ")
            .await?;
        expect(page.get_by_label("Nome da sessão do multiplexador", true))
            .to_have_value("mprj")
            .await?;
        expect(page.get_by_text(
            "Valores sugeridos foram inferidos do diretório selecionado.",
            true,
        ))
        .to_be_visible()
        .await?;
        get_button(page, "Criar projeto").click(None).await?;
        expect(page.get_by_text("Projeto \"MPRJ\" criado", true))
            .to_be_visible()
            .await?;
        Ok(())
    }
    .await;
    spec.finish(outcome).await
}
