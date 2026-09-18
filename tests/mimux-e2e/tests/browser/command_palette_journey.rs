//! A command and its nested menu placement persist through the served client.
use anyhow::Result;
use mimux_e2e::{app::ServerOptions, handles, spec::Spec};
use playwright_rs::expect;

use crate::support::{
    create_text_action, dialog, get_button, get_button_within, get_tab, open_layout_workspace,
};

#[tokio::test]
async fn action_definitions_and_nested_placement_persist() -> Result<()> {
    let spec = Spec::start("command_palette_journey", ServerOptions::default()).await?;
    let outcome = async {
        let page = &spec.session.page;
        open_layout_workspace(page, &spec.server).await?;
        get_tab(page, "Menu").click(None).await?;
        get_button(page, "Arrange").click(None).await?;
        get_button(page, "Remove Cycle theme").click(None).await?;
        page.locator(handles::COMMAND_PALETTE_ADD_ENTRY)
            .click(None)
            .await?;
        create_text_action(page, "List files", "ls -la").await?;
        get_button(page, "Remove Settings").click(None).await?;
        page.locator(handles::COMMAND_PALETTE_ADD_ENTRY)
            .click(None)
            .await?;
        page.locator(handles::COMMAND_PALETTE_CREATE_SUBMENU)
            .click(None)
            .await?;
        page.locator(handles::COMMAND_PALETTE_SUBMENU_LABEL)
            .fill("Tools", None)
            .await?;
        page.locator(handles::COMMAND_PALETTE_SUBMENU_FIRST_ENTRY)
            .click(None)
            .await?;
        get_button_within(&dialog(page), "List files")
            .click(None)
            .await?;
        page.locator(handles::COMMAND_PALETTE_SUBMENU_SUBMIT)
            .click(None)
            .await?;
        expect(page.locator(handles::COMMAND_PALETTE_SUBMENU_LABEL))
            .to_be_hidden()
            .await?;
        crate::support::save_setup(page, handles::COMMAND_PALETTE_SAVE.value()).await?;
        page.reload(None).await?;
        get_tab(page, "Menu").click(None).await?;
        get_button(page, "Open Tools").click(None).await?;
        get_button(page, "Edit List files").click(None).await?;
        expect(page.locator(handles::TERMINAL_ACTION_TEXT))
            .to_have_value("ls -la")
            .await?;
        Ok(())
    }
    .await;
    spec.finish(outcome).await
}
