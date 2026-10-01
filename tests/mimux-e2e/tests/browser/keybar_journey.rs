//! A shared action is edited in context and reused across saved setups.
use anyhow::Result;
use mimux_e2e::{app::ServerOptions, handles, spec::Spec};
use playwright_rs::expect;

use crate::support::{
    create_text_action, dialog, get_button, get_button_within, get_tab, open_layout_workspace,
};

#[tokio::test]
async fn keybar_and_shared_action_persist() -> Result<()> {
    let spec = Spec::start("keybar_journey", ServerOptions::default()).await?;
    let outcome = async {
        let page = &spec.session.page;
        open_layout_workspace(page, &spec.server).await?;
        get_button(page, "Arrange").click(None).await?;
        get_button(page, "Arrange Escape").click(None).await?;
        get_button(page, "Remove Escape").click(None).await?;
        page.locator(handles::PROFILE_KEYBAR_ADD_ACTION)
            .click(None)
            .await?;
        create_text_action(page, "Git status", "git status --short").await?;
        get_button(page, "Done").click(None).await?;
        get_button(page, "Edit Git status").click(None).await?;
        page.locator(handles::TERMINAL_ACTION_LABEL)
            .fill("Working tree", None)
            .await?;
        page.locator(handles::TERMINAL_ACTION_UPDATE)
            .click(None)
            .await?;
        expect(page.locator(handles::TERMINAL_ACTION_LABEL))
            .to_be_hidden()
            .await?;
        crate::support::save_setup(page, handles::PROFILE_KEYBAR_SAVE.value()).await?;
        get_tab(page, "Menu").click(None).await?;
        page.locator(handles::COMMAND_PALETTE_ADD_ENTRY)
            .click(None)
            .await?;
        get_button_within(&dialog(page), "Working tree")
            .click(None)
            .await?;
        crate::support::save_setup(page, handles::COMMAND_PALETTE_SAVE.value()).await?;
        page.reload(None).await?;
        expect(get_button(page, "Edit Working tree"))
            .to_be_visible()
            .await?;
        expect(get_button(page, "Edit Escape"))
            .to_have_count(0)
            .await?;
        get_tab(page, "Menu").click(None).await?;
        expect(get_button(page, "Edit Working tree"))
            .to_be_visible()
            .await?;
        Ok(())
    }
    .await;
    spec.finish(outcome).await
}
