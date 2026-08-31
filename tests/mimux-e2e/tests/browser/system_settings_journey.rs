//! Host-wide settings configuration through the browser UI.

use anyhow::Result;
use mimux_e2e::{
    app::{self, ServerOptions},
    console, handles,
};
use playwright_rs::{expect, protocol::SelectOption};

use crate::support::{Spec, get_button};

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

        get_button(page, "Settings").click(None).await?;
        page.locator(handles::SYSTEM_SETTINGS_ROW)
            .click(None)
            .await?;
        let reloaded = page.locator(handles::TERMINAL_SHELL_LIFECYCLE);
        expect(reloaded).to_have_value("tmux").await?;
        expect(page.locator(handles::AUTOSTART))
            .to_have_value("enabled")
            .await?;
        errors.assert_silent()
    }
    .await;

    spec.finish(outcome).await
}
