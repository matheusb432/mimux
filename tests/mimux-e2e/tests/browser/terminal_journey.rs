//! Persistent terminal sessions across tab and application navigation.

use anyhow::Result;
use mimux_e2e::{
    app::{self, ServerOptions, TrackedProjectSeed},
    console, handles, terminal,
};
use playwright_rs::expect;

use crate::support::{Spec, attribute_values, focus_terminal};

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
            false,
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

        page.locator(handles::terminal_tab(ALPHA_SESSION))
            .click(None)
            .await?;
        terminal::expect_buffer_contains(page, "alpha-kept").await?;

        page.locator(handles::APPBAR_NAV).click(None).await?;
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
