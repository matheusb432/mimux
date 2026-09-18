//! Profile creation and project presentation across Terminal and Files.

use anyhow::Result;
use mimux_e2e::{
    app::{self, ServerOptions, TrackedProjectSeed},
    handles,
    spec::Spec,
};
use playwright_rs::{
    expect,
    protocol::{AriaRole, GetByRoleOptions, Page},
};

use crate::support::{attribute_values, dialog, filter_has_text, get_button, get_button_within};

async fn open_profiles(
    page: &Page,
    server: &app::ServerProcess,
    settings_label: &str,
    profiles_label: &str,
) -> Result<()> {
    server.authorize(page).await?;
    page.goto(&server.origin(), None).await?;
    get_button(page, settings_label).click(None).await?;
    let profiles = page.locator(handles::PROFILES_SETTINGS_ROW);
    expect(filter_has_text(&profiles, profiles_label))
        .to_be_visible()
        .await?;
    profiles.click(None).await?;
    Ok(())
}

async fn add_profile(page: &Page, profile_name: &str) -> Result<()> {
    page.locator(handles::PROFILE_CREATE_TRIGGER)
        .click(None)
        .await?;
    expect(page.locator(handles::PROFILE_NAME_INPUT))
        .to_be_focused()
        .await?;
    page.locator(handles::PROFILE_NAME_INPUT)
        .fill(profile_name, None)
        .await?;
    crate::support::capture_form_viewports(page, "profile_creation").await?;
    page.locator(handles::PROFILE_NAME_INPUT)
        .press("Enter", None)
        .await?;
    Ok(())
}

async fn configure_work_profile(page: &Page, server: &app::ServerProcess) -> Result<()> {
    open_profiles(page, server, "Settings", "Profiles").await?;
    add_profile(page, "work").await?;
    let work = page.get_by_test_id(&handles::profile_row("work"));
    expect(work.clone()).to_be_visible().await?;
    expect(dialog(page)).to_have_count(0).await?;

    work.click(None).await?;
    get_button(page, "Set work active").click(None).await?;
    expect(get_button(page, "Set work active"))
        .to_be_disabled()
        .await?;
    get_button(page, "Projects").click(None).await?;
    expect(get_button(page, "Save changes"))
        .to_be_disabled()
        .await?;

    page.locator(handles::PROFILE_ADD_PROJECT_TRIGGER)
        .click(None)
        .await?;
    let picker = filter_has_text(&dialog(page), "Add projects to \"work\"");
    picker
        .get_by_test_id(&handles::profile_project_option("ATL"))
        .click(None)
        .await?;
    picker
        .get_by_test_id(&handles::profile_project_option("SMP"))
        .click(None)
        .await?;
    get_button_within(&picker, "Add 2 projects")
        .click(None)
        .await?;

    get_button(page, "Details").click(None).await?;
    let file_scope = page.get_by_label("Enable viewing files outside work's project folders", true);
    page.get_by_text("Outside project folders", true)
        .click(None)
        .await?;
    expect(file_scope.clone()).to_be_checked().await?;
    get_button(page, "Save").click(None).await?;
    expect(get_button(page, "Save")).to_be_disabled().await?;
    page.get_by_text("Outside project folders", true)
        .click(None)
        .await?;
    expect(file_scope).not().to_be_checked().await?;
    get_button(page, "Save").click(None).await?;
    expect(get_button(page, "Save")).to_be_disabled().await?;
    get_button(page, "Projects").click(None).await?;
    get_button(page, "Move SMP up").click(None).await?;
    crate::support::capture_form_viewports(page, "profile_projects_draft").await?;
    expect(page.get_by_text("Unsaved", true))
        .to_be_visible()
        .await?;
    get_button(page, "Save changes").click(None).await?;
    expect(page.get_by_text("Saved projects for \"work\"", true))
        .to_be_visible()
        .await?;
    expect(get_button(page, "Save changes"))
        .to_be_disabled()
        .await?;
    Ok(())
}

async fn assert_project_consumers(page: &Page) -> Result<()> {
    page.locator(handles::TERMINAL_TAB_BUTTON)
        .click(None)
        .await?;
    expect(page.locator(handles::SESSION_BUTTON))
        .to_have_count(2)
        .await?;
    assert_eq!(
        attribute_values(&page.locator(handles::SESSION_BUTTON), "data-tab-name").await?,
        ["sample_work", "atlas_work"]
    );
    page.locator(handles::FILES_TAB_BUTTON).click(None).await?;
    expect(page.locator(handles::file_row("atlas")))
        .to_be_visible()
        .await?;
    expect(page.locator(handles::file_row("sample-project")))
        .to_be_visible()
        .await?;
    Ok(())
}

async fn switch_back_to_work_from_terminal(page: &Page) -> Result<()> {
    let profile_switcher = page.locator(handles::TERMINAL_PROFILE_SWITCHER);
    expect(profile_switcher.clone()).to_be_visible().await?;
    expect(profile_switcher.clone())
        .to_have_attribute("aria-label", "Switch active profile, current: personal")
        .await?;
    profile_switcher.click(None).await?;

    let profiles = page.get_by_role(
        AriaRole::Radiogroup,
        Some(GetByRoleOptions::default().name("Profiles").exact(true)),
    );
    expect(profiles.clone()).to_be_visible().await?;
    expect(profiles.get_by_text("2 projects", true))
        .to_be_visible()
        .await?;
    expect(profiles.get_by_text("0 projects", true))
        .to_be_visible()
        .await?;

    let personal = profiles.get_by_role(
        AriaRole::Radio,
        Some(GetByRoleOptions::default().name("personal").exact(true)),
    );
    let work = profiles.get_by_role(
        AriaRole::Radio,
        Some(GetByRoleOptions::default().name("work").exact(true)),
    );
    expect(personal).to_be_checked().await?;
    expect(work.clone()).to_be_unchecked().await?;
    filter_has_text(&profiles.locator("label"), "work")
        .click(None)
        .await?;

    expect(profiles).to_have_count(0).await?;
    let profile_switcher = page.locator(handles::TERMINAL_PROFILE_SWITCHER);
    expect(profile_switcher.clone()).to_be_visible().await?;
    expect(profile_switcher.clone())
        .to_have_attribute("aria-label", "Switch active profile, current: work")
        .await?;
    expect(profile_switcher).to_be_focused().await?;
    Ok(())
}

/// A user can configure profiles, switch from Terminal, and see the active profile across the app.
#[tokio::test]
async fn configured_profile_reaches_terminal_and_files() -> Result<()> {
    let workspace = tempfile::tempdir()?;
    let atlas_path = workspace.path().join("atlas");
    let sample_path = workspace.path().join("sample-project");
    std::fs::create_dir(&atlas_path)?;
    std::fs::create_dir(&sample_path)?;
    std::fs::write(atlas_path.join("README.md"), "atlas fixture\n")?;
    std::fs::write(sample_path.join("README.md"), "sample fixture\n")?;

    let options = ServerOptions::tracked_projects(vec![
        TrackedProjectSeed::new(&atlas_path, "ATL", "atlas", "atlas_work"),
        TrackedProjectSeed::new(&sample_path, "SMP", "sample-project", "sample_work"),
    ])?;
    let spec = Spec::start("profile_journey", options).await?;
    let outcome = async {
        let server = &spec.server;
        server
            .client()
            .await?
            .profiles()
            .create_profile(mimux_client::request(
                mimux_wire::pb::CreateProfileRequest {
                    profile_name: "personal".to_owned(),
                },
            ))
            .await?;
        let page = &spec.session.page;

        configure_work_profile(page, server).await?;
        assert_project_consumers(page).await?;
        page.reload(None).await?;
        assert_project_consumers(page).await?;

        page.locator(handles::TERMINAL_TAB_BUTTON)
            .click(None)
            .await?;
        page.locator(handles::TERMINAL_PROFILE_SWITCHER)
            .click(None)
            .await?;
        let profiles = page.get_by_role(
            AriaRole::Radiogroup,
            Some(GetByRoleOptions::default().name("Profiles").exact(true)),
        );
        filter_has_text(&profiles.locator("label"), "personal")
            .click(None)
            .await?;
        expect(page.locator(handles::SESSION_BUTTON))
            .to_have_count(0)
            .await?;
        switch_back_to_work_from_terminal(page).await?;
        expect(page.locator(handles::SESSION_BUTTON))
            .to_have_count(2)
            .await?;

        page.locator(handles::FILES_TAB_BUTTON).click(None).await?;
        expect(page.locator(handles::file_row("atlas")))
            .to_be_visible()
            .await?;
        expect(page.locator(handles::file_row("sample-project")))
            .to_be_visible()
            .await?;

        page.locator(handles::TERMINAL_TAB_BUTTON)
            .click(None)
            .await?;
        let profile_switcher = page.locator(handles::TERMINAL_PROFILE_SWITCHER);
        expect(profile_switcher.clone())
            .to_have_attribute("aria-label", "Switch active profile, current: work")
            .await?;
        profile_switcher.click(None).await?;
        let profiles = page.get_by_role(
            AriaRole::Radiogroup,
            Some(GetByRoleOptions::default().name("Profiles").exact(true)),
        );
        expect(profiles.get_by_role(
            AriaRole::Radio,
            Some(GetByRoleOptions::default().name("work").exact(true)),
        ))
        .to_be_checked()
        .await?;
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}
