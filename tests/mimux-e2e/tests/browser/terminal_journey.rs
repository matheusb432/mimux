//! Persistent terminal sessions across tab and application navigation.

use anyhow::{Context as _, Result};
use mimux_e2e::{
    app::{ProfileFileFilterSeed, ServerOptions, TrackedProjectSeed},
    console, handles,
    spec::Spec,
    terminal,
};
use playwright_rs::{expect, expect_page};

use crate::support::{
    TerminalSwipeDirection, attribute_values, focus_terminal_session, get_button_within,
    swipe_terminal,
};

const ALPHA_SESSION: &str = "alpha_work";
const BETA_SESSION: &str = "beta_work";
const GAMMA_SESSION: &str = "gamma_work";

async fn expect_tracked_project_tabs(page: &playwright_rs::protocol::Page) -> Result<()> {
    let tabs = page.locator(handles::TERMINAL_TAB_ITEM);
    expect(tabs.clone()).to_have_count(3).await?;
    assert_eq!(
        attribute_values(&tabs, "data-tab-name").await?,
        [ALPHA_SESSION, BETA_SESSION, GAMMA_SESSION]
    );
    Ok(())
}

async fn close_project_tab_without_deleting_session(
    page: &playwright_rs::protocol::Page,
    session_name: &str,
    replacement_url: &str,
) -> Result<()> {
    let tab = page.locator(handles::terminal_tab(session_name));
    get_button_within(&tab, "Close terminal tab")
        .click(None)
        .await?;
    expect(get_button_within(&tab, "Close terminal tab"))
        .to_have_count(0)
        .await?;
    expect_page(page).to_have_url(replacement_url).await?;
    page.locator(handles::TERMINAL_PICKER_NAVIGATION)
        .click(None)
        .await?;
    expect(page.locator(handles::session_button(session_name)))
        .to_be_visible()
        .await?;
    Ok(())
}

/// A user can keep multiple tracked terminals interactive while navigating through the app.
#[tokio::test]
async fn tracked_terminals_survive_tab_and_application_navigation() -> Result<()> {
    let workspace = tempfile::tempdir()?;
    let alpha_path = workspace.path().join("alpha");
    let beta_path = workspace.path().join("beta");
    let gamma_path = workspace.path().join("gamma");
    std::fs::create_dir(&alpha_path)?;
    std::fs::create_dir(&beta_path)?;
    std::fs::create_dir(&gamma_path)?;
    std::fs::write(alpha_path.join("alpha.txt"), "alpha file\n")?;
    std::fs::write(beta_path.join("beta.txt"), "beta file\n")?;

    let options = ServerOptions::tracked_profile(
        "work",
        vec![
            TrackedProjectSeed::new(&alpha_path, "ALP", "alpha", ALPHA_SESSION),
            TrackedProjectSeed::new(&beta_path, "BET", "beta", BETA_SESSION),
            TrackedProjectSeed::new(&gamma_path, "GAM", "gamma", GAMMA_SESSION),
        ],
        ProfileFileFilterSeed::ProfileProjects,
    )?;
    let spec = Spec::start("terminal_journey", options).await?;
    let outcome = async {
        let server = &spec.server;
        let page = &spec.session.page;
        let errors = console::capture_errors(page).await?;

        server.authorize(page).await?;

        page.goto(&server.url(&format!("/?term={ALPHA_SESSION}")), None)
            .await?;
        expect(page.locator(handles::TERM_HOST))
            .to_be_visible()
            .await?;
        expect_tracked_project_tabs(page).await?;

        focus_terminal_session(page, ALPHA_SESSION).await?;
        page.keyboard().type_text("alpha-kept", None).await?;
        terminal::expect_output_contains(page, "alpha-kept").await?;

        page.locator(handles::terminal_tab(GAMMA_SESSION))
            .click(None)
            .await?;
        focus_terminal_session(page, GAMMA_SESSION).await?;
        page.keyboard().type_text("gamma-kept", None).await?;
        terminal::expect_output_contains(page, "gamma-kept").await?;

        page.locator(handles::terminal_tab(BETA_SESSION))
            .click(None)
            .await?;
        focus_terminal_session(page, BETA_SESSION).await?;
        page.keyboard().type_text("beta-kept", None).await?;
        terminal::expect_output_contains(page, "beta-kept").await?;

        page.locator(handles::terminal_tab(GAMMA_SESSION))
            .click(None)
            .await?;
        terminal::expect_output_contains(page, "gamma-kept").await?;

        swipe_terminal(page, TerminalSwipeDirection::Right).await?;
        expect_page(page)
            .to_have_url(&server.url("/workspaces/projects/bet/1/terminal"))
            .await?;
        terminal::expect_output_contains(page, "beta-kept").await?;

        swipe_terminal(page, TerminalSwipeDirection::Left).await?;
        expect_page(page)
            .to_have_url(&server.url("/workspaces/projects/gam/1/terminal"))
            .await?;
        terminal::expect_output_contains(page, "gamma-kept").await?;

        swipe_terminal(page, TerminalSwipeDirection::Right).await?;
        expect_page(page)
            .to_have_url(&server.url("/workspaces/projects/bet/1/terminal"))
            .await?;
        terminal::expect_output_contains(page, "beta-kept").await?;

        errors
            .assert_silent()
            .context("before changing workspace section")?;
        terminal::open_controls(page).await?;
        crate::support::get_button(page, "Files")
            .click(None)
            .await?;
        expect(page.locator(handles::file_row("beta.txt")))
            .to_be_visible()
            .await?;

        errors
            .assert_silent()
            .context("before changing workspace section")?;
        terminal::open_controls(page).await?;
        crate::support::get_button(page, "Terminal")
            .click(None)
            .await?;
        terminal::expect_output_contains(page, "beta-kept").await?;
        errors
            .assert_silent()
            .context("after returning to Terminal")?;
        focus_terminal_session(page, BETA_SESSION).await?;
        page.keyboard()
            .type_text("beta-after-navigation", None)
            .await?;
        terminal::expect_output_contains(page, "beta-after-navigation").await?;

        close_project_tab_without_deleting_session(
            page,
            BETA_SESSION,
            &server.url("/workspaces/projects/gam/1/terminal"),
        )
        .await?;
        errors.assert_silent()
    }
    .await;

    spec.finish(outcome).await
}
