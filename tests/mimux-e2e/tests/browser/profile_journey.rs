//! Profile creation and project presentation across Terminal and Files.

use anyhow::Result;
use mimux_e2e::{
    app::{self, ServerOptions, TrackedProjectSeed},
    handles,
};
use playwright_rs::{expect, protocol::Page};

use crate::support::{
    Spec, attribute_values, dialog, filter_has_text, get_button, get_button_containing_within,
    get_button_within,
};

fn project_appearance_mark_selector(icon: &str, color: &str) -> String {
    format!(
        "{}[data-project-icon=\"{icon}\"][data-project-color=\"{color}\"]",
        handles::PROJECT_APPEARANCE_MARK.selector()
    )
}

async fn open_profiles(
    page: &Page,
    server: &app::ServerProcess,
    settings_label: &str,
    profiles_label: &str,
) -> Result<()> {
    page.goto(&server.origin(), None).await?;
    get_button(page, settings_label).click(None).await?;
    page.locator(format!("button:has-text(\"{profiles_label}\")"))
        .click(None)
        .await?;
    Ok(())
}

async fn add_profile(page: &Page, profile_name: &str) -> Result<()> {
    page.locator("button:has-text(\"New profile\")")
        .click(None)
        .await?;
    page.locator("input[placeholder=\"e.g. work\"]")
        .fill(profile_name, None)
        .await?;
    get_button_within(&dialog(page), "Add").click(None).await?;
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
        expect(page.locator(handles::APP_TITLE))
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
        let profile = page.locator(handles::profile_trigger("trabalho"));
        expect(profile.clone()).to_be_visible().await?;
        expect(profile.get_by_text("0 projetos", true))
            .to_be_visible()
            .await?;
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}

/// A user can configure one profile and see its ordered project presentation across the app.
#[tokio::test]
async fn configured_profile_reaches_terminal_and_files() -> Result<()> {
    let Some(spec) = Spec::start("profile_journey").await? else {
        return Ok(());
    };

    let outcome = async {
        let workspace = tempfile::tempdir()?;
        let mimux_path = workspace.path().join("mimux");
        let sample_path = workspace.path().join("sample-project");
        std::fs::create_dir(&mimux_path)?;
        std::fs::create_dir(&sample_path)?;
        std::fs::write(mimux_path.join("README.md"), "mimux project\n")?;
        std::fs::write(sample_path.join("README.md"), "sample project\n")?;

        let options = ServerOptions::tracked_projects(vec![
            TrackedProjectSeed::new(&mimux_path, "MUX", "mimux", "mimux-work"),
            TrackedProjectSeed::new(&sample_path, "SMP", "sample-project", "sample-work"),
        ])?;
        let server = app::start(options).await?;
        let page = &spec.session.page;

        open_profiles(page, &server, "Settings", "Profiles").await?;
        add_profile(page, "work").await?;
        let work = page.locator(handles::profile_trigger("work"));
        expect(work.clone()).to_be_visible().await?;
        expect(dialog(page)).to_have_count(0).await?;

        work.click(None).await?;
        get_button(page, "Set work active").click(None).await?;
        expect(get_button(page, "Set work active"))
            .to_have_attribute("aria-pressed", "true")
            .await?;
        get_button(page, "Edit").click(None).await?;

        get_button_containing_within(&page.locator("body"), "Add project")
            .click(None)
            .await?;
        let picker = filter_has_text(&dialog(page), "Add projects to \"work\"");
        get_button_containing_within(&picker, "mimux")
            .first()
            .click(None)
            .await?;
        get_button_containing_within(&picker, "sample-project")
            .first()
            .click(None)
            .await?;
        get_button_within(&picker, "Add 2 projects")
            .click(None)
            .await?;
        expect(page.get_by_text("Added 2 projects to \"work\"", false))
            .to_be_visible()
            .await?;

        get_button(page, "Move SMP up").click(None).await?;
        expect(page.get_by_text("Moved \"SMP\"", false))
            .to_be_visible()
            .await?;

        get_button(page, "Edit MUX icon and color")
            .click(None)
            .await?;
        let appearance = dialog(page);
        let icon_search = appearance.get_by_label("Search Lucide icons", false);
        icon_search.fill("gamepad", None).await?;
        get_button_within(&appearance, "Gamepad 2")
            .click(None)
            .await?;
        get_button_within(&appearance, "Teal").click(None).await?;
        get_button_within(&appearance, "Save").click(None).await?;
        expect(page.get_by_text("Updated appearance for \"MUX\"", false))
            .to_be_visible()
            .await?;
        get_button(page, "Done").click(None).await?;

        let saved_mark = project_appearance_mark_selector("gamepad-2", "#39a89f");
        page.locator(handles::TERMINAL_TAB_BUTTON)
            .click(None)
            .await?;
        expect(page.locator(handles::SESSION_BUTTON))
            .to_have_count(2)
            .await?;
        assert_eq!(
            attribute_values(&page.locator(handles::SESSION_BUTTON), "data-tab-name").await?,
            ["sample-work", "mimux-work"]
        );
        let mimux_session = page.locator(format!(
            "{}[data-tab-name=\"mimux-work\"]",
            handles::SESSION_BUTTON.selector()
        ));
        expect(mimux_session.locator(&saved_mark))
            .to_be_visible()
            .await?;

        page.locator(handles::FILES_TAB_BUTTON).click(None).await?;
        expect(
            page.locator(handles::file_row("mimux"))
                .locator(&saved_mark),
        )
        .to_be_visible()
        .await?;
        expect(page.locator(handles::file_row("sample-project")))
            .to_be_visible()
            .await?;
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}
