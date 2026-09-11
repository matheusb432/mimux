//! System settings configuration through the browser UI.

use anyhow::Result;
use mimux_e2e::{
    app::{self, ServerOptions},
    console, handles,
};
use playwright_rs::{expect, protocol::SelectOption};

use crate::support::{Spec, filter_has_text, get_button};

const APPLICATION_THEME: &str = "[role=\"radiogroup\"][aria-label=\"Application theme\"]";

#[tokio::test]
async fn layout_report_is_available_for_sharing() -> Result<()> {
    let Some(spec) = Spec::start("system_settings_layout_report").await? else {
        return Ok(());
    };
    let outcome = async {
        let server = app::start(ServerOptions::default()).await?;
        let page = &spec.session.page;
        server.authorize(page).await?;
        page.goto(&server.url("/settings/system"), None).await?;
        get_button(page, "Copy layout report").click(None).await?;
        let report = page.get_by_label("Layout report", true);
        expect(report.clone()).to_be_visible().await?;
        for field in [
            "Mimux layout report v1",
            "fixedInsetHeight:",
            "100dvh:",
            "100lvh:",
            "safeArea:",
            "#app: top=",
        ] {
            expect(report.clone()).to_contain_text(field).await?;
        }
        Ok(())
    }
    .await;
    spec.finish(outcome).await
}

/// Language follows the browser until the user persists an explicit device-local choice.
#[tokio::test]
async fn application_language_switches_immediately_and_persists_explicit_choice() -> Result<()> {
    let Some(spec) = Spec::start_with("system_settings_application_language", |options| {
        options.locale("pt-BR".to_owned())
    })
    .await?
    else {
        return Ok(());
    };

    let outcome = async {
        let server = app::start(ServerOptions::default()).await?;
        let page = &spec.session.page;
        let errors = console::capture_errors(page).await?;

        server.authorize(page).await?;

        page.goto(&server.url("/"), None).await?;
        expect(page.locator("html"))
            .to_have_attribute("lang", "pt-BR")
            .await?;
        get_button(page, "Configurações").click(None).await?;
        let language = page.locator(handles::APPLICATION_LANGUAGE);
        expect(language.clone()).to_have_count(0).await?;
        page.locator(handles::SYSTEM_SETTINGS_ROW)
            .click(None)
            .await?;

        expect(language.clone()).to_be_visible().await?;
        expect(language.clone()).to_have_value("browser").await?;
        expect(page.get_by_text("Atual: Português (Brasil)", true))
            .to_be_visible()
            .await?;
        expect(page.locator(
            "[role=\"radiogroup\"] + [data-testid=\"settings-card\"] [data-testid=\"application-language\"]",
        ))
        .to_be_visible()
        .await?;

        language
            .select_option(SelectOption::Label("English".to_owned()), None)
            .await?;
        expect(language.clone()).to_have_value("en").await?;
        expect(page.locator("html"))
            .to_have_attribute("lang", "en")
            .await?;
        expect(page.locator(handles::APP_BAR_TITLE))
            .to_have_text("System")
            .await?;
        expect(page.locator(handles::FILES_TAB_BUTTON))
            .to_have_text("FILES")
            .await?;
        expect(language.locator("option[value=\"browser\"]"))
            .to_have_text("Use browser language")
            .await?;
        expect(
            page.locator(handles::AUTOSTART)
                .locator("option[value=\"disabled\"]"),
        )
        .to_have_text("Disabled")
            .await?;

        server.authorize(page).await?;

        page.goto(&server.url("/"), None).await?;
        expect(page.locator("html"))
            .to_have_attribute("lang", "en")
            .await?;
        get_button(page, "Settings").click(None).await?;
        page.locator(handles::SYSTEM_SETTINGS_ROW)
            .click(None)
            .await?;
        let language = page.locator(handles::APPLICATION_LANGUAGE);
        expect(language.clone()).to_have_value("en").await?;

        language
            .select_option(SelectOption::Label("Português (Brasil)".to_owned()), None)
            .await?;
        expect(language.clone()).to_have_value("pt-BR").await?;
        expect(page.locator(handles::APP_BAR_TITLE))
            .to_have_text("Sistema")
            .await?;
        language
            .select_option(
                SelectOption::Label("Usar idioma do navegador".to_owned()),
                None,
            )
            .await?;
        expect(language).to_have_value("browser").await?;
        expect(page.get_by_text("Atual: Português (Brasil)", true))
            .to_be_visible()
            .await?;

        server.authorize(page).await?;

        page.goto(&server.url("/"), None).await?;
        expect(page.locator("html"))
            .to_have_attribute("lang", "pt-BR")
            .await?;
        get_button(page, "Configurações").click(None).await?;
        page.locator(handles::SYSTEM_SETTINGS_ROW)
            .click(None)
            .await?;
        expect(page.locator(handles::APPLICATION_LANGUAGE))
            .to_have_value("browser")
            .await?;
        errors.assert_silent()
    }
    .await;

    spec.finish(outcome).await
}

/// The application theme is configured under System and remains device-local across page loads.
#[tokio::test]
async fn application_theme_is_configured_in_system_settings() -> Result<()> {
    let Some(spec) = Spec::start("system_settings_application_theme").await? else {
        return Ok(());
    };

    let outcome = async {
        let server = app::start(ServerOptions::default()).await?;
        let page = &spec.session.page;
        let errors = console::capture_errors(page).await?;

        server.authorize(page).await?;

        page.goto(&server.url("/"), None).await?;
        get_button(page, "Settings").click(None).await?;
        let application_theme = page.locator(APPLICATION_THEME);
        expect(application_theme.clone()).to_have_count(0).await?;

        page.locator(handles::SYSTEM_SETTINGS_ROW)
            .click(None)
            .await?;
        expect(application_theme.clone()).to_be_visible().await?;
        let paper_theme = filter_has_text(&application_theme.locator("[role=\"radio\"]"), "Paper");
        paper_theme.click(None).await?;
        expect(paper_theme)
            .to_have_attribute("aria-checked", "true")
            .await?;
        expect(page.locator("html"))
            .to_have_attribute("data-theme", "paper")
            .await?;

        server.authorize(page).await?;

        page.goto(&server.url("/"), None).await?;
        expect(page.locator("html"))
            .to_have_attribute("data-theme", "paper")
            .await?;
        get_button(page, "Settings").click(None).await?;
        expect(application_theme.clone()).to_have_count(0).await?;
        page.locator(handles::SYSTEM_SETTINGS_ROW)
            .click(None)
            .await?;
        expect(application_theme.clone()).to_be_visible().await?;
        expect(filter_has_text(
            &application_theme.locator("[role=\"radio\"]"),
            "Paper",
        ))
        .to_have_attribute("aria-checked", "true")
        .await?;
        errors.assert_silent()
    }
    .await;

    spec.finish(outcome).await
}

/// Host settings persist and explain their runtime semantics.
#[tokio::test]
async fn system_settings_persist_and_explain_runtime_semantics() -> Result<()> {
    let Some(spec) = Spec::start("system_settings_terminal_lifecycle").await? else {
        return Ok(());
    };

    let outcome = async {
        let server = app::start(ServerOptions::default()).await?;
        let page = &spec.session.page;
        let errors = console::capture_errors(page).await?;

        server.authorize(page).await?;

        page.goto(&server.url("/"), None).await?;
        get_button(page, "Settings").click(None).await?;
        page.locator(handles::SYSTEM_SETTINGS_ROW)
            .click(None)
            .await?;
        let selector = page.locator(handles::TERMINAL_SHELL_LIFECYCLE);
        expect(selector.clone()).to_be_visible().await?;
        expect(selector.clone()).to_have_value("shell").await?;

        selector
            .select_option(SelectOption::Label("tmux".to_owned()), None)
            .await?;
        expect(selector.clone()).to_have_value("tmux").await?;
        expect(page.get_by_text("Restart Mimux Server to apply this global change.", false))
            .to_be_visible()
            .await?;

        let autostart = page.locator(handles::AUTOSTART);
        expect(autostart.clone()).to_have_value("disabled").await?;
        autostart
            .select_option(SelectOption::Label("Enabled".to_owned()), None)
            .await?;
        expect(autostart.clone()).to_have_value("enabled").await?;
        expect(page.get_by_text("Mimux autostart enabled.", false))
            .to_be_visible()
            .await?;

        let file_icon_theme = page.locator(handles::FILE_ICON_THEME);
        expect(file_icon_theme.clone())
            .to_have_value("catppuccin_latte")
            .await?;
        file_icon_theme
            .select_option(SelectOption::Label("Material Icon Theme".to_owned()), None)
            .await?;
        expect(file_icon_theme).to_have_value("material").await?;
        expect(page.get_by_text("File icon theme saved.", false))
            .to_be_visible()
            .await?;

        page.locator(handles::FILES_TAB_BUTTON).click(None).await?;
        expect(page.locator("[data-file-icon-theme=\"material\"]").first())
            .to_be_visible()
            .await?;

        page.locator(handles::TERMINAL_TAB_BUTTON)
            .click(None)
            .await?;
        get_button(page, "Settings").click(None).await?;
        page.locator(handles::SYSTEM_SETTINGS_ROW)
            .click(None)
            .await?;
        let reloaded = page.locator(handles::TERMINAL_SHELL_LIFECYCLE);
        expect(reloaded).to_have_value("tmux").await?;
        expect(page.locator(handles::AUTOSTART))
            .to_have_value("enabled")
            .await?;
        expect(page.locator(handles::FILE_ICON_THEME))
            .to_have_value("material")
            .await?;
        errors.assert_silent()
    }
    .await;

    spec.finish(outcome).await
}
