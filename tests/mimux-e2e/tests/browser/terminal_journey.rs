//! Persistent terminal sessions across tab and application navigation.

use anyhow::Result;
use mimux_e2e::{
    app::{self, ProfileFileFilterSeed, ServerOptions, TrackedProjectSeed},
    console, handles, terminal,
};
use playwright_rs::{expect, expect_page};

use crate::support::{
    HorizontalSwipeDirection, Spec, attribute_values, dialog, filter_has_text, focus_terminal,
    get_button, get_button_within, swipe_terminal,
};

const ALPHA_SESSION: &str = "alpha-work";
const BETA_SESSION: &str = "beta-work";

/// A user can keep multiple tracked terminals interactive while navigating through the app.
#[tokio::test]
async fn tracked_terminals_survive_tab_and_application_navigation() -> Result<()> {
    let Some(spec) = Spec::start("terminal_journey").await? else {
        return Ok(());
    };

    let outcome = async {
        let workspace = tempfile::tempdir()?;
        let alpha_path = workspace.path().join("alpha");
        let beta_path = workspace.path().join("beta");
        std::fs::create_dir(&alpha_path)?;
        std::fs::create_dir(&beta_path)?;
        std::fs::write(alpha_path.join("alpha.txt"), "alpha file\n")?;
        std::fs::write(beta_path.join("beta.txt"), "beta file\n")?;

        let options = ServerOptions::tracked_profile(
            "work",
            vec![
                TrackedProjectSeed::new(&alpha_path, "ALP", "alpha", ALPHA_SESSION),
                TrackedProjectSeed::new(&beta_path, "BET", "beta", BETA_SESSION),
            ],
            ProfileFileFilterSeed::ProfileProjects,
        )?;
        let server = app::start(options).await?;
        let page = &spec.session.page;
        let errors = console::capture_errors(page).await?;

        page.goto(&server.url(&format!("/?term={ALPHA_SESSION}")), None)
            .await?;
        expect(page.locator(handles::TERM_HOST))
            .to_be_visible()
            .await?;
        expect(page.locator(handles::TERMINAL_TAB_ITEM))
            .to_have_count(2)
            .await?;
        assert_eq!(
            attribute_values(&page.locator(handles::TERMINAL_TAB_ITEM), "data-tab-name").await?,
            [ALPHA_SESSION, BETA_SESSION]
        );

        focus_terminal(page).await?;
        page.keyboard().type_text("alpha-kept", None).await?;
        terminal::expect_buffer_contains(page, "alpha-kept").await?;

        page.locator(handles::terminal_tab(BETA_SESSION))
            .click(None)
            .await?;
        focus_terminal(page).await?;
        page.keyboard().type_text("beta-kept", None).await?;
        terminal::expect_buffer_contains(page, "beta-kept").await?;

        swipe_terminal(page, HorizontalSwipeDirection::Right).await?;
        expect_page(page)
            .to_have_url(&server.url(&format!("/terminal?term={ALPHA_SESSION}")))
            .await?;
        terminal::expect_buffer_contains(page, "alpha-kept").await?;

        swipe_terminal(page, HorizontalSwipeDirection::Left).await?;
        expect_page(page)
            .to_have_url(&server.url(&format!("/terminal?term={BETA_SESSION}")))
            .await?;
        terminal::expect_buffer_contains(page, "beta-kept").await?;

        page.locator(handles::TERMINAL_PICKER_NAVIGATION)
            .click(None)
            .await?;
        page.locator(handles::FILES_TAB_BUTTON).click(None).await?;
        expect(page.locator(handles::file_row("alpha")))
            .to_be_visible()
            .await?;
        expect(page.locator(handles::file_row("beta")))
            .to_be_visible()
            .await?;

        page.locator(handles::TERMINAL_TAB_BUTTON)
            .click(None)
            .await?;
        page.locator(format!(
            "{}[data-tab-name=\"{BETA_SESSION}\"]",
            handles::SESSION_BUTTON.selector()
        ))
        .click(None)
        .await?;
        terminal::expect_buffer_contains(page, "beta-kept").await?;
        focus_terminal(page).await?;
        page.keyboard()
            .type_text("beta-after-navigation", None)
            .await?;
        terminal::expect_buffer_contains(page, "beta-after-navigation").await?;
        errors.assert_silent()
    }
    .await;

    spec.finish(outcome).await
}

#[tokio::test]
async fn terminal_plus_actions_open_the_active_profiles_add_project_dialog() -> Result<()> {
    let Some(spec) = Spec::start("terminal_add_project_actions").await? else {
        return Ok(());
    };

    let outcome = async {
        let workspace = tempfile::tempdir()?;
        let project_path = workspace.path().join("mimux");
        std::fs::create_dir(&project_path)?;
        let options = ServerOptions::tracked_profile(
            "work",
            vec![TrackedProjectSeed::new(
                &project_path,
                "MUX",
                "mimux",
                "mimux-work",
            )],
            ProfileFileFilterSeed::ProfileProjects,
        )?;
        let server = app::start(options).await?;
        let page = &spec.session.page;

        page.goto(&server.origin(), None).await?;
        get_button(page, "+ Add project").click(None).await?;
        let picker_dialog = filter_has_text(&dialog(page), "Add projects to \"work\"");
        expect(picker_dialog.clone()).to_be_visible().await?;
        get_button_within(&picker_dialog, "Cancel")
            .click(None)
            .await?;

        page.locator(format!(
            "{}[data-tab-name=\"mimux-work\"]",
            handles::SESSION_BUTTON.selector()
        ))
        .click(None)
        .await?;
        expect(page.locator(handles::TERM_HOST))
            .to_be_visible()
            .await?;
        get_button(page, "+ Add project").click(None).await?;
        expect(filter_has_text(&dialog(page), "Add projects to \"work\""))
            .to_be_visible()
            .await?;
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}

#[tokio::test]
async fn add_project_without_an_active_profile_opens_profile_settings() -> Result<()> {
    let Some(spec) = Spec::start("terminal_add_project_without_profile").await? else {
        return Ok(());
    };

    let outcome = async {
        let server = app::start(ServerOptions::default()).await?;
        let page = &spec.session.page;

        page.goto(&server.origin(), None).await?;
        get_button(page, "+ Add project").click(None).await?;
        expect_page(page)
            .to_have_url(&server.url("/settings/profiles"))
            .await?;
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}

#[tokio::test]
async fn missing_tmux_session_returns_to_picker_with_creation_todo() -> Result<()> {
    let Some(spec) = Spec::start("terminal_missing_tmux_session").await? else {
        return Ok(());
    };

    let outcome = async {
        let workspace = tempfile::tempdir()?;
        let project_path = workspace.path().join("existing");
        std::fs::create_dir(&project_path)?;
        let options = ServerOptions::tracked_projects(vec![TrackedProjectSeed::new(
            &project_path,
            "EXT",
            "existing",
            "existing-work",
        )])?;
        let server = app::start(options).await?;
        let page = &spec.session.page;

        page.goto(&server.url("/terminal?term=missing"), None)
            .await?;
        expect(filter_has_text(
            &dialog(page),
            "TODO: enable creation of tmux session",
        ))
        .to_be_visible()
        .await?;
        expect_page(page).to_have_url(&server.url("/")).await?;
        expect(page.locator(handles::TERM_HOST))
            .to_have_count(0)
            .await?;
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}
