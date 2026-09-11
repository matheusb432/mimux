//! Shared terminal-action lifecycle and multi-profile placement from Terminal settings.

use anyhow::{Result, ensure};
use mimux_e2e::{
    app::{self, ServerOptions},
    handles,
};
use playwright_rs::{
    expect,
    protocol::{Locator, Page},
};

use crate::support::{Spec, filter_has_text, get_button};

async fn create_profile(page: &Page, name: &str) -> Result<()> {
    page.locator(handles::PROFILE_CREATE_TRIGGER)
        .click(None)
        .await?;
    page.locator(handles::PROFILE_NAME_INPUT)
        .fill(name, None)
        .await?;
    page.locator(handles::PROFILE_CREATE_SUBMIT)
        .click(None)
        .await?;
    Ok(())
}

async fn create_profiles(page: &Page, server: &app::ServerProcess) -> Result<()> {
    server.authorize(page).await?;
    page.goto(&server.origin(), None).await?;
    get_button(page, "Settings").click(None).await?;
    filter_has_text(&page.locator(handles::PROFILES_SETTINGS_ROW), "Profiles")
        .click(None)
        .await?;
    create_profile(page, "work").await?;
    create_profile(page, "phone").await?;
    page.locator(handles::APP_BAR_NAVIGATION)
        .click(None)
        .await?;
    Ok(())
}

async fn open_shared_actions(page: &Page) -> Result<()> {
    page.locator(handles::TERMINAL_SETTINGS_ROW)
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
    page.locator(handles::TERMINAL_ACTION_CREATE)
        .click(None)
        .await?;
    expect(page.locator(handles::APP_BAR_TITLE))
        .to_have_text("Placements")
        .await?;
    Ok(())
}

fn palette_checkbox(page: &Page, profile_id: i64) -> Locator {
    page.get_by_test_id(&handles::terminal_action_placement_palette_root(profile_id))
}

fn keybar_checkbox(page: &Page, profile_id: i64) -> Locator {
    page.get_by_test_id(&handles::terminal_action_placement_keybar(profile_id))
}

async fn ensure_checkbox_label(control: &Locator, expected: &str) -> Result<()> {
    let label: Option<String> = control
        .evaluate(
            "element => element.querySelector('input')?.getAttribute('aria-label')",
            None::<&()>,
        )
        .await?;
    ensure!(
        label.as_deref() == Some(expected),
        "placement checkbox label was {label:?}; expected {expected:?}"
    );
    Ok(())
}

async fn set_profile_placement(
    page: &Page,
    profile_id: i64,
    palette: bool,
    keybar: bool,
) -> Result<()> {
    page.get_by_test_id(&handles::terminal_action_placement_profile(profile_id))
        .click(None)
        .await?;
    if palette {
        let menu = palette_checkbox(page, profile_id);
        ensure_checkbox_label(&menu, "Place in Main").await?;
        menu.click(None).await?;
    }
    if keybar {
        let keybar = keybar_checkbox(page, profile_id);
        ensure_checkbox_label(&keybar, "Place in keybar").await?;
        keybar.click(None).await?;
    }
    page.get_by_test_id(&handles::terminal_action_placement_profile(profile_id))
        .click(None)
        .await?;
    Ok(())
}

async fn clear_profile_placement(
    page: &Page,
    profile_id: i64,
    palette: bool,
    keybar: bool,
) -> Result<()> {
    page.get_by_test_id(&handles::terminal_action_placement_profile(profile_id))
        .click(None)
        .await?;
    if palette {
        palette_checkbox(page, profile_id).click(None).await?;
    }
    if keybar {
        keybar_checkbox(page, profile_id).click(None).await?;
    }
    page.get_by_test_id(&handles::terminal_action_placement_profile(profile_id))
        .click(None)
        .await?;
    Ok(())
}

/// A shared action can be managed independently and placed atomically across profiles.
#[tokio::test]
async fn shared_action_catalog_controls_definition_placements_and_deletion() -> Result<()> {
    let Some(spec) = Spec::start("shared_actions_journey").await? else {
        return Ok(());
    };

    let outcome = async {
        let server = app::start(ServerOptions::default()).await?;
        let page = &spec.session.page;

        create_profiles(page, &server).await?;
        open_shared_actions(page).await?;
        create_text_action(page).await?;

        set_profile_placement(page, 1, true, true).await?;
        set_profile_placement(page, 2, true, false).await?;
        page.locator(handles::TERMINAL_ACTION_PLACEMENTS_SAVE)
            .click(None)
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
        expect(get_button(page, "Delete shared action"))
            .to_be_disabled()
            .await?;

        page.locator(handles::TERMINAL_ACTION_PLACEMENTS)
            .click(None)
            .await?;
        clear_profile_placement(page, 1, true, true).await?;
        clear_profile_placement(page, 2, true, false).await?;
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
