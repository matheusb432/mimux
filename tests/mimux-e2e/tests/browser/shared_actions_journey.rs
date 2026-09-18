//! Shared terminal-action lifecycle and shared setup placement from Terminal settings.

use anyhow::Result;
use mimux_e2e::{
    app::{self, ServerOptions},
    handles,
    spec::Spec,
};
use playwright_rs::{
    expect,
    protocol::{Locator, Page},
};

use crate::support::get_button;

async fn create_setups(page: &Page, server: &app::ServerProcess) -> Result<()> {
    use mimux_client::request;
    use mimux_wire::pb;
    crate::support::name_default_terminal_setups(server, "work").await?;
    let client = server.client().await?;
    let graph = client
        .terminal_actions()
        .get_command_palette_menu_graph(request(pb::GetCommandPaletteMenuGraphRequest {
            cmd_palette_menu_id: 1,
        }))
        .await?
        .into_inner()
        .command_palette
        .unwrap();
    let mut menus = graph.menus;
    menus[0].label = "phone".to_owned();
    client
        .terminal_actions()
        .create_command_palette_menu_graph(request(pb::CreateCommandPaletteMenuGraphRequest {
            graph: Some(pb::CommandPaletteMenuGraph {
                root_command_palette_menu_id: graph.root_command_palette_menu_id,
                menus,
            }),
        }))
        .await?;
    client
        .terminal_actions()
        .create_terminal_keybar(request(pb::CreateTerminalKeybarRequest {
            title: "phone".to_owned(),
            actions: vec![],
        }))
        .await?;
    server.authorize(page).await?;
    page.goto(&server.origin(), None).await?;
    get_button(page, "Settings").click(None).await?;
    Ok(())
}

async fn open_shared_actions(page: &Page) -> Result<()> {
    page.locator(handles::TERMINAL_SETTINGS_ROW)
        .click(None)
        .await?;
    page.get_by_test_id("terminal-layout-settings-row")
        .click(None)
        .await?;
    page.get_by_test_id("layout-workspace-manage")
        .click(None)
        .await?;
    page.locator(handles::TERMINAL_SHARED_ACTIONS_ROW)
        .click(None)
        .await?;
    expect(page.locator(handles::APP_BAR_TITLE))
        .to_have_text("Shared actions")
        .await?;
    Ok(())
}

async fn create_text_action(page: &Page) -> Result<()> {
    page.locator(handles::TERMINAL_ACTION_CATALOG_CREATE)
        .click(None)
        .await?;
    page.locator(handles::TERMINAL_ACTION_LABEL)
        .fill("Git status", None)
        .await?;
    page.locator(handles::TERMINAL_ACTION_TYPE_TEXT)
        .click(None)
        .await?;
    page.locator(handles::TERMINAL_ACTION_TEXT)
        .fill("git status --short", None)
        .await?;
    page.locator(handles::TERMINAL_ACTION_SUBMIT_TEXT)
        .click(None)
        .await?;
    crate::support::capture_form_viewports(page, "shared_action_creation").await?;
    page.locator(handles::TERMINAL_ACTION_CREATE)
        .click(None)
        .await?;
    expect(page.locator(handles::APP_BAR_TITLE))
        .to_have_text("Placements")
        .await?;
    Ok(())
}

fn palette_checkbox(page: &Page, setup_id: i64) -> Locator {
    page.get_by_test_id(&format!("terminal-action-menu-{setup_id}"))
}

fn keybar_checkbox(page: &Page, setup_id: i64) -> Locator {
    page.get_by_test_id(&format!("terminal-action-keybar-{setup_id}"))
}

async fn ensure_checkbox_label(control: &Locator, expected: &str) -> Result<()> {
    expect(control.locator("input"))
        .to_have_attribute("aria-label", expected)
        .await?;
    Ok(())
}

async fn set_placement(page: &Page, setup_id: i64, palette: bool, keybar: bool) -> Result<()> {
    if palette {
        let menu = palette_checkbox(page, setup_id);
        ensure_checkbox_label(&menu, if setup_id == 1 { "work" } else { "phone" }).await?;
        menu.click(None).await?;
    }
    if keybar {
        let keybar = keybar_checkbox(page, setup_id);
        ensure_checkbox_label(&keybar, if setup_id == 1 { "work" } else { "phone" }).await?;
        keybar.click(None).await?;
    }
    Ok(())
}

async fn clear_placement(page: &Page, setup_id: i64, palette: bool, keybar: bool) -> Result<()> {
    if palette {
        palette_checkbox(page, setup_id).click(None).await?;
    }
    if keybar {
        keybar_checkbox(page, setup_id).click(None).await?;
    }
    Ok(())
}

/// A shared action can be managed independently and placed atomically across setups.
#[tokio::test]
async fn shared_action_catalog_controls_definition_placements_and_deletion() -> Result<()> {
    let server_options = ServerOptions::default();
    let spec = Spec::start("shared_actions_journey", server_options).await?;
    let outcome = async {
        let server = &spec.server;
        let page = &spec.session.page;

        create_setups(page, server).await?;
        open_shared_actions(page).await?;
        create_text_action(page).await?;

        set_placement(page, 1, true, true).await?;
        set_placement(page, 2, true, false).await?;
        page.locator(handles::TERMINAL_ACTION_PLACEMENTS_SAVE)
            .click(None)
            .await?;
        expect(page.locator(handles::TERMINAL_ACTION_PLACEMENTS_SAVE))
            .to_have_attribute("aria-busy", "false")
            .await?;
        expect(page.locator(handles::TERMINAL_ACTION_PLACEMENTS_SAVE))
            .to_be_disabled()
            .await?;

        page.locator(handles::APP_BAR_NAVIGATION)
            .click(None)
            .await?;
        expect(page.get_by_text("3 saved placements", true))
            .to_be_visible()
            .await?;
        page.locator(handles::TERMINAL_ACTION_LABEL)
            .fill("Git status short", None)
            .await?;
        page.locator(handles::TERMINAL_ACTION_UPDATE)
            .click(None)
            .await?;
        expect(page.locator(handles::TERMINAL_ACTION_UPDATE))
            .to_have_attribute("aria-busy", "false")
            .await?;
        expect(get_button(page, "Delete shared action"))
            .to_be_disabled()
            .await?;

        page.locator(handles::TERMINAL_ACTION_PLACEMENTS)
            .click(None)
            .await?;
        clear_placement(page, 1, true, true).await?;
        clear_placement(page, 2, true, false).await?;
        page.locator(handles::TERMINAL_ACTION_PLACEMENTS_SAVE)
            .click(None)
            .await?;
        expect(page.locator(handles::TERMINAL_ACTION_PLACEMENTS_SAVE))
            .to_have_attribute("aria-busy", "false")
            .await?;
        expect(page.locator(handles::TERMINAL_ACTION_PLACEMENTS_SAVE))
            .to_be_disabled()
            .await?;

        page.locator(handles::APP_BAR_NAVIGATION)
            .click(None)
            .await?;
        expect(page.locator(handles::TERMINAL_ACTION_LABEL))
            .to_have_value("Git status short")
            .await?;
        get_button(page, "Delete shared action").click(None).await?;
        page.locator(handles::TERMINAL_ACTION_DELETE)
            .click(None)
            .await?;
        expect(page.locator(handles::APP_BAR_TITLE))
            .to_have_text("Shared actions")
            .await?;
        expect(page.get_by_text("Git status short", true))
            .to_be_hidden()
            .await?;
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}
