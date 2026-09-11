//! Per-profile keybar editing and shared-action reuse through the served client.

use anyhow::Result;
use mimux_e2e::{
    app::{self, ServerOptions},
    handles,
};
use playwright_rs::{expect, protocol::Page};

use crate::support::{Spec, dialog, filter_has_text, get_button, get_button_within, get_list};

async fn expect_ordered_action(page: &Page, label: &str) -> Result<()> {
    let action = get_list(page, "Ordered actions").get_by_text(label, true);
    expect(action.clone()).to_have_count(1).await?;
    action.scroll_into_view_if_needed().await?;
    expect(action).to_be_visible().await?;
    Ok(())
}

async fn expect_icon_only_ordered_action(page: &Page) -> Result<()> {
    let action = get_button(page, "Edit Terminal");
    expect(action.clone()).to_be_visible().await?;
    expect(action.clone())
        .not()
        .to_contain_text("Terminal")
        .await?;
    expect(action).to_contain_text("Shared / Ctrl + G").await?;
    Ok(())
}

async fn create_profile_and_open_keybar(page: &Page, server: &app::ServerProcess) -> Result<()> {
    server.authorize(page).await?;
    page.goto(&server.origin(), None).await?;
    get_button(page, "Settings").click(None).await?;
    filter_has_text(&page.locator(handles::PROFILES_SETTINGS_ROW), "Profiles")
        .click(None)
        .await?;
    page.locator(handles::PROFILE_CREATE_TRIGGER)
        .click(None)
        .await?;
    page.locator(handles::PROFILE_NAME_INPUT)
        .fill("work", None)
        .await?;
    page.locator(handles::PROFILE_CREATE_SUBMIT)
        .click(None)
        .await?;
    page.get_by_test_id(&handles::profile_row("work"))
        .click(None)
        .await?;
    expect(page.locator(handles::APP_BAR_TITLE))
        .to_have_text("work")
        .await?;
    expect(page.locator(handles::PROFILE_KEYBAR_ROW))
        .to_have_count(1)
        .await?;
    page.locator(handles::PROFILE_KEYBAR_ROW)
        .click(None)
        .await?;
    expect(page.locator(handles::APP_BAR_TITLE))
        .to_have_text("Keybar")
        .await?;
    Ok(())
}

async fn create_shared_keybar_action(page: &Page) -> Result<()> {
    page.locator(handles::PROFILE_KEYBAR_ADD_ACTION)
        .click(None)
        .await?;
    page.locator(handles::TERMINAL_ACTION_CREATE_TRIGGER)
        .click(None)
        .await?;
    page.locator(handles::TERMINAL_ACTION_LABEL)
        .fill("Git status", None)
        .await?;
    page.locator(handles::TERMINAL_ACTION_ICON_SEARCH)
        .fill("terminal", None)
        .await?;
    page.get_by_test_id(&handles::terminal_action_icon_option("terminal"))
        .click(None)
        .await?;
    page.locator(handles::TERMINAL_ACTION_KEY_COMBINATION)
        .click(None)
        .await?;
    let key_picker = dialog(page);
    key_picker
        .get_by_test_id(&format!(
            "{}-key-g",
            handles::TERMINAL_ACTION_KEY_COMBINATION.value()
        ))
        .click(None)
        .await?;
    get_button_within(&key_picker, "Ctrl").click(None).await?;
    key_picker
        .get_by_test_id(&format!(
            "{}-apply",
            handles::TERMINAL_ACTION_KEY_COMBINATION.value()
        ))
        .click(None)
        .await?;
    get_button(page, "Pink").click(None).await?;
    page.locator(handles::TERMINAL_ACTION_CREATE)
        .click(None)
        .await?;
    expect_ordered_action(page, "Git status").await?;
    Ok(())
}

async fn edit_shared_keybar_action_to_icon_only(page: &Page) -> Result<()> {
    get_button(page, "Edit Git status").click(None).await?;
    expect(page.locator(handles::APP_BAR_TITLE))
        .to_have_text("Edit shared action")
        .await?;
    expect(page.locator(handles::TERMINAL_ACTION_COLOR))
        .to_have_value("#ef72a8")
        .await?;
    page.locator(handles::TERMINAL_ACTION_LABEL)
        .fill("", None)
        .await?;
    page.locator(handles::TERMINAL_ACTION_UPDATE)
        .click(None)
        .await?;

    expect_icon_only_ordered_action(page).await?;
    let preview = page.locator(handles::PROFILE_KEYBAR_PREVIEW);
    let icon_only_action = get_button_within(&preview, "Terminal");
    expect(icon_only_action.clone()).to_have_text("").await?;
    expect(icon_only_action.locator("svg"))
        .to_have_count(1)
        .await?;
    Ok(())
}

/// A profile keybar draft persists atomically and its new action is reusable by the palette.
#[tokio::test]
async fn profile_keybar_and_shared_action_persist() -> Result<()> {
    let Some(spec) = Spec::start("keybar_journey").await? else {
        return Ok(());
    };

    let outcome = async {
        let server = app::start(ServerOptions::default()).await?;
        let page = &spec.session.page;
        create_profile_and_open_keybar(page, &server).await?;

        expect(page.get_by_test_id(&handles::profile_keybar_placement("built-in:escape")))
            .to_be_visible()
            .await?;
        get_button(page, "Remove Escape").click(None).await?;
        create_shared_keybar_action(page).await?;
        edit_shared_keybar_action_to_icon_only(page).await?;
        page.locator(handles::PROFILE_KEYBAR_SAVE)
            .click(None)
            .await?;
        expect(page.get_by_text("Saved keybar for \"work\"", true))
            .to_be_visible()
            .await?;

        page.locator(handles::APP_BAR_NAVIGATION)
            .click(None)
            .await?;
        page.locator(handles::PROFILE_KEYBAR_ROW)
            .click(None)
            .await?;
        expect(page.get_by_test_id(&handles::profile_keybar_placement("built-in:escape")))
            .to_have_count(0)
            .await?;
        expect_icon_only_ordered_action(page).await?;

        page.locator(handles::APP_BAR_NAVIGATION)
            .click(None)
            .await?;
        page.locator(handles::PROFILE_COMMAND_PALETTE_ROW)
            .click(None)
            .await?;
        page.locator(handles::COMMAND_PALETTE_ADD_ENTRY)
            .click(None)
            .await?;
        let icon_only_action = get_button_within(&dialog(page), "Terminal");
        expect(icon_only_action.clone()).to_be_visible().await?;
        expect(icon_only_action)
            .not()
            .to_contain_text("Terminal")
            .await?;
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}
