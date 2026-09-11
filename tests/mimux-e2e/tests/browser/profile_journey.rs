//! Profile creation and project presentation across Terminal and Files.

use anyhow::Result;
use mimux_e2e::{
    app::{self, ServerOptions, TrackedProjectSeed},
    handles,
};
use playwright_rs::{
    expect,
    protocol::{AriaRole, GetByRoleOptions, Page},
};

use crate::support::{
    Spec, attribute_values, dialog, filter_has_text, get_button, get_button_within,
};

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
    page.locator(handles::PROFILE_CREATE_SUBMIT)
        .click(None)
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
        .to_have_attribute("aria-pressed", "true")
        .await?;
    let edit_profile = get_button(page, "Edit");
    expect(edit_profile.locator("svg")).to_have_count(1).await?;
    edit_profile.click(None).await?;
    expect(get_button(page, "Cancel")).to_be_visible().await?;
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

    get_button(page, "Move SMP up").click(None).await?;
    expect(page.get_by_text("Unsaved", true))
        .to_be_visible()
        .await?;
    get_button(page, "Save changes").click(None).await?;
    expect(page.get_by_text("Saved projects for \"work\"", true))
        .to_be_visible()
        .await?;
    expect(get_button(page, "Edit")).to_be_visible().await?;
    page.locator(handles::APP_BAR_NAVIGATION)
        .click(None)
        .await?;
    page.locator(handles::APP_BAR_NAVIGATION)
        .click(None)
        .await?;
    page.locator(handles::PROJECTS_SETTINGS_ROW)
        .click(None)
        .await?;
    Ok(())
}

async fn set_atlas_appearance(page: &Page) -> Result<()> {
    let default_mark = handles::project_appearance_mark("folder-git-2", "#f47700");
    expect(
        page.get_by_test_id(&handles::project_row("ATL"))
            .get_by_test_id(&default_mark),
    )
    .to_be_visible()
    .await?;

    page.get_by_label("Open ATL settings", true)
        .click(None)
        .await?;
    get_button(page, "Appearance").click(None).await?;
    page.locator(handles::PROJECT_ICON_SEARCH)
        .fill("gamepad", None)
        .await?;
    page.get_by_test_id(&handles::project_icon_option("gamepad-2"))
        .click(None)
        .await?;
    page.locator(handles::PROJECT_CUSTOM_COLOR_INPUT)
        .fill("#123abc", None)
        .await?;
    get_button(page, "Save appearance").click(None).await?;
    expect(page.get_by_text("Updated appearance for \"ATL\"", false))
        .to_be_visible()
        .await?;
    page.locator(handles::APP_BAR_NAVIGATION)
        .click(None)
        .await?;
    Ok(())
}

async fn assert_project_consumers(page: &Page, appearance_mark: &str) -> Result<()> {
    expect(
        page.get_by_test_id(&handles::project_row("ATL"))
            .get_by_test_id(appearance_mark),
    )
    .to_be_visible()
    .await?;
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
    let atlas_session = page.locator(handles::session_button("atlas_work"));
    expect(atlas_session.get_by_test_id(appearance_mark))
        .to_be_visible()
        .await?;

    page.locator(handles::FILES_TAB_BUTTON).click(None).await?;
    expect(
        page.locator(handles::file_row("atlas"))
            .get_by_test_id(appearance_mark),
    )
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
    expect(profile_switcher.clone()).to_have_text("").await?;
    expect(profile_switcher.locator("svg"))
        .to_have_count(1)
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

/// The profile overview follows the browser locale for its complete user journey.
#[tokio::test]
async fn profile_overview_uses_brazilian_portuguese() -> Result<()> {
    let Some(spec) = Spec::start_with("profile_overview_pt_br", |options| {
        options.locale("pt".to_owned())
    })
    .await?
    else {
        return Ok(());
    };

    let outcome = async {
        let server = app::start(ServerOptions::default()).await?;
        let page = &spec.session.page;

        open_profiles(page, &server, "Configurações", "Perfis").await?;
        expect(page.locator("html"))
            .to_have_attribute("lang", "pt-BR")
            .await?;
        expect(page.locator(handles::APP_BAR_TITLE))
            .to_have_text("Perfis")
            .await?;
        expect(page.get_by_text("Nenhum perfil ainda - adicione um abaixo.", true))
            .to_be_visible()
            .await?;

        get_button(page, "+ Novo perfil").click(None).await?;
        let profile_dialog = dialog(page);
        expect(profile_dialog.get_by_text("Novo perfil", true))
            .to_be_visible()
            .await?;
        expect(profile_dialog.get_by_text("Adicione projetos a ele pela lista de perfis.", true))
            .to_be_visible()
            .await?;
        profile_dialog
            .get_by_label("Nome do perfil", false)
            .fill("trabalho", None)
            .await?;
        get_button_within(&profile_dialog, "Adicionar")
            .click(None)
            .await?;

        expect(page.get_by_text("Perfil \"trabalho\" adicionado", true))
            .to_be_visible()
            .await?;
        let profile = page.get_by_test_id(&handles::profile_row("trabalho"));
        expect(profile.clone()).to_be_visible().await?;
        expect(profile.get_by_text("0 projetos", true))
            .to_be_visible()
            .await?;
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}

/// A user can configure profiles, switch from Terminal, and see the active profile across the app.
#[tokio::test]
async fn configured_profile_reaches_terminal_and_files() -> Result<()> {
    let Some(spec) = Spec::start("profile_journey").await? else {
        return Ok(());
    };

    let outcome = async {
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
        let server = app::start(options).await?;
        let page = &spec.session.page;

        configure_work_profile(page, &server).await?;
        set_atlas_appearance(page).await?;
        let saved_mark = handles::project_appearance_mark("gamepad-2", "#123abc");
        assert_project_consumers(page, &saved_mark).await?;

        page.locator(handles::TERMINAL_TAB_BUTTON)
            .click(None)
            .await?;
        expect(page.locator(handles::TERMINAL_PROFILE_SWITCHER))
            .to_have_count(0)
            .await?;

        get_button(page, "Settings").click(None).await?;
        page.locator(handles::PROFILES_SETTINGS_ROW)
            .click(None)
            .await?;
        add_profile(page, "personal").await?;
        page.get_by_test_id(&handles::profile_row("personal"))
            .click(None)
            .await?;
        get_button(page, "Set personal active").click(None).await?;
        expect(get_button(page, "Set personal active"))
            .to_have_attribute("aria-pressed", "true")
            .await?;

        page.locator(handles::TERMINAL_TAB_BUTTON)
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
