//! Profile creation and project presentation across Terminal and Files.

use anyhow::Result;
use mimux_e2e::{
    app::{self, ServerOptions, TrackedProjectSeed},
    handles, pointer,
    spec::Spec,
    terminal,
};
use mimux_ui_contracts::TestId;
use playwright_rs::{
    expect, expect_page,
    protocol::{AriaRole, FilterOptions, GetByRoleOptions, Locator, Page},
};

use crate::support::{
    attribute_values, dialog, filter_has_text, get_button, get_button_within, set_disclosure_open,
};

async fn open_home(page: &Page, server: &app::ServerProcess) -> Result<()> {
    server.authorize(page).await?;
    page.goto(&server.origin(), None).await?;
    Ok(())
}

async fn add_profile(page: &Page, profile_name: &str) -> Result<()> {
    page.locator(handles::TERMINAL_PROFILE_SWITCHER)
        .click(None)
        .await?;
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

async fn manage_work_projects(page: &Page) -> Result<()> {
    let gesture_help = get_button(page, "About project gestures");
    expect(gesture_help.clone()).to_be_visible().await?;
    gesture_help.click(None).await?;
    expect(gesture_help.clone())
        .to_have_attribute("aria-expanded", "true")
        .await?;
    gesture_help.click(None).await?;
    let atlas = page.get_by_test_id(&handles::profile_project_option("ATL"));
    let atlas_surface = atlas.locator(".profile-project-row-surface");
    pointer::swipe_horizontal(page, &atlas_surface, -0.9).await?;
    expect(atlas.locator(".profile-project-row"))
        .to_have_attribute("data-membership", "selected")
        .await?;
    pointer::swipe_horizontal(page, &atlas_surface, -0.3).await?;
    get_button(page, "Remove ATL from work").click(None).await?;
    expect(atlas.locator(".profile-project-row"))
        .to_have_attribute("data-membership", "available")
        .await?;
    pointer::swipe_horizontal(page, &atlas_surface, -0.9).await?;

    let sample = page.get_by_test_id(&handles::profile_project_option("SMP"));
    pointer::swipe_horizontal(page, &sample.locator(".profile-project-row-surface"), -0.9).await?;
    get_button(page, "Project actions for SMP")
        .click(None)
        .await?;
    let menu = page.get_by_role(AriaRole::Menu, None);
    let menu_items = menu.get_by_role(AriaRole::Menuitem, None);
    expect(menu_items).to_have_count(3).await?;
    menu.get_by_role(
        AriaRole::Menuitem,
        Some(
            GetByRoleOptions::default()
                .name("Move to start")
                .exact(true),
        ),
    )
    .click(None)
    .await?;
    expect(sample.locator(".profile-project-position"))
        .to_have_text("1")
        .await?;
    let sample_drag = sample.locator(".profile-project-row");
    pointer::drag_vertical(page, &sample_drag, 80.0).await?;
    expect(sample.locator(".profile-project-position"))
        .to_have_text("2")
        .await?;
    pointer::drag_vertical(page, &sample_drag, -80.0).await?;
    expect(sample.locator(".profile-project-position"))
        .to_have_text("1")
        .await?;
    // The first row's menu overlaps its successor and must remain clickable.
    get_button(page, "Project actions for SMP")
        .click(None)
        .await?;
    page.get_by_role(
        AriaRole::Menuitem,
        Some(GetByRoleOptions::default().name("Move to end").exact(true)),
    )
    .click(None)
    .await?;
    expect(sample.locator(".profile-project-position"))
        .to_have_text("2")
        .await?;
    get_button(page, "Project actions for SMP")
        .click(None)
        .await?;
    page.get_by_role(
        AriaRole::Menuitem,
        Some(
            GetByRoleOptions::default()
                .name("Move to start")
                .exact(true),
        ),
    )
    .click(None)
    .await?;
    expect(sample.locator(".profile-project-position"))
        .to_have_text("1")
        .await?;
    Ok(())
}

/// Opens a profile editor disclosure section, clicking its summary only while it is closed.
async fn open_profile_section(page: &Page, section: TestId) -> Result<Locator> {
    let section = page.locator(section);
    set_disclosure_open(&section, true).await?;
    Ok(section)
}

async fn configure_work_profile(page: &Page, server: &app::ServerProcess) -> Result<()> {
    open_home(page, server).await?;
    add_profile(page, "work").await?;
    expect(dialog(page)).to_have_count(0).await?;

    let details = open_profile_section(page, handles::PROFILE_DETAILS_SECTION).await?;
    let activate = get_button_within(&details, "Set work active");
    activate.click(None).await?;
    expect(activate).to_be_disabled().await?;
    set_disclosure_open(&details, false).await?;
    expect(get_button(page, "Save changes"))
        .to_be_disabled()
        .await?;

    manage_work_projects(page).await?;

    open_profile_section(page, handles::PROFILE_DETAILS_SECTION).await?;
    // A filter's inner locator matches relative to each candidate, so it starts from the page.
    let file_scope = page.get_by_label("Enable viewing files outside work's project folders", true);
    let file_scope_row = details
        .locator("label")
        .filter(FilterOptions::default().has(file_scope.clone()));
    let save_details = get_button_within(&details, "Save");
    file_scope_row.click(None).await?;
    expect(file_scope.clone()).to_be_checked().await?;
    save_details.click(None).await?;
    expect(save_details.clone()).to_be_disabled().await?;
    file_scope_row.click(None).await?;
    expect(file_scope).not().to_be_checked().await?;
    save_details.click(None).await?;
    expect(save_details).to_be_disabled().await?;
    set_disclosure_open(&details, false).await?;
    crate::support::capture_form_viewports(page, "profile_projects_draft").await?;
    let save_projects = get_button(page, "Save changes");
    expect(save_projects.clone()).to_be_enabled().await?;
    save_projects.click(None).await?;
    expect(save_projects.clone()).to_be_disabled().await?;
    expect(save_projects)
        .to_have_attribute("aria-busy", "false")
        .await?;
    Ok(())
}

async fn assert_project_consumers(page: &Page) -> Result<()> {
    if page.url().contains("/files") {
        page.locator(handles::TERMINAL_TAB_BUTTON)
            .click(None)
            .await?;
    } else {
        page.locator(handles::APP_BAR_NAVIGATION)
            .click(None)
            .await?;
    }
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

/// Leaves a hidden project Files view mounted behind Home.
async fn visit_project_files_then_home(page: &Page) -> Result<()> {
    page.locator(handles::session_button("sample_work"))
        .click(None)
        .await?;
    terminal::open_controls(page).await?;
    get_button(page, "Files").click(None).await?;
    expect(page.locator(handles::file_row("README.md")))
        .to_be_visible()
        .await?;
    terminal::open_controls(page).await?;
    page.locator(handles::TERMINAL_PICKER_NAVIGATION)
        .click(None)
        .await?;
    Ok(())
}

async fn switch_back_to_work_from_terminal(page: &Page) -> Result<()> {
    let profile_switcher = page.locator(handles::TERMINAL_PROFILE_SWITCHER);
    expect(profile_switcher.clone()).to_be_visible().await?;
    profile_switcher.click(None).await?;

    let profiles = page.get_by_role(
        AriaRole::Radiogroup,
        Some(GetByRoleOptions::default().name("Profiles").exact(true)),
    );
    expect(profiles.clone()).to_be_visible().await?;
    expect(filter_has_text(&profiles.locator("label"), "work"))
        .to_have_attribute("data-project-count", "2")
        .await?;
    expect(filter_has_text(&profiles.locator("label"), "personal"))
        .to_have_attribute("data-project-count", "0")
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
        visit_project_files_then_home(page).await?;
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
        expect_page(page).to_have_url(&server.url("/")).await?;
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
        page.locator(handles::TERMINAL_PROFILE_SWITCHER)
            .click(None)
            .await?;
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
