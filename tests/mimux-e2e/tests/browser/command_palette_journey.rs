//! Profile command-palette definition and placement through the served client.

use anyhow::Result;
use mimux_e2e::{
    app::{self, ProfileFileFilterSeed, ServerOptions, TrackedProjectSeed},
    handles,
};
use playwright_rs::{
    expect,
    protocol::{Page, Viewport},
};

use crate::support::{Spec, dialog, filter_has_text, get_button, get_button_within, get_group};

async fn open_profile_command_palette(
    page: &Page,
    server: &app::ServerProcess,
    create_profile: bool,
) -> Result<()> {
    server.authorize(page).await?;
    page.goto(&server.origin(), None).await?;
    get_button(page, "Settings").click(None).await?;
    filter_has_text(&page.locator(handles::PROFILES_SETTINGS_ROW), "Profiles")
        .click(None)
        .await?;

    if create_profile {
        page.locator(handles::PROFILE_CREATE_TRIGGER)
            .click(None)
            .await?;
        page.locator(handles::PROFILE_NAME_INPUT)
            .fill("work", None)
            .await?;
        page.locator(handles::PROFILE_CREATE_SUBMIT)
            .click(None)
            .await?;
    }

    page.get_by_test_id(&handles::profile_row("work"))
        .click(None)
        .await?;
    page.locator(handles::PROFILE_COMMAND_PALETTE_ROW)
        .click(None)
        .await?;
    expect(page.locator(handles::APP_BAR_TITLE))
        .to_have_text("Command palette")
        .await?;
    Ok(())
}

async fn define_and_place_shortcut(page: &Page) -> Result<()> {
    get_button(page, "Remove Cycle theme").click(None).await?;
    page.locator(handles::COMMAND_PALETTE_ADD_ENTRY)
        .click(None)
        .await?;
    page.locator(handles::TERMINAL_ACTION_CREATE_TRIGGER)
        .click(None)
        .await?;

    page.locator(handles::TERMINAL_ACTION_LABEL)
        .fill("Git status", None)
        .await?;
    page.locator(handles::TERMINAL_ACTION_ICON_SEARCH)
        .fill("git branch", None)
        .await?;
    page.get_by_test_id(&handles::terminal_action_icon_option("git-branch"))
        .click(None)
        .await?;

    let teal = get_button(page, "Teal");
    teal.focus().await?;
    teal.press("Space", None).await?;
    expect(page.locator(handles::TERMINAL_ACTION_COLOR))
        .to_have_value("#39a89f")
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

    page.locator(handles::TERMINAL_ACTION_CREATE)
        .click(None)
        .await?;
    expect(page.get_by_text("Git status", true))
        .to_be_visible()
        .await?;
    expect(page.get_by_text("Shared / Ctrl + G", true))
        .to_be_visible()
        .await?;
    let save_palette = page.locator(handles::COMMAND_PALETTE_SAVE);
    expect(save_palette.clone())
        .to_have_attribute("aria-label", "Save palette")
        .await?;
    expect(save_palette.clone()).to_have_text("").await?;
    expect(save_palette.locator("svg")).to_have_count(1).await?;
    save_palette.click(None).await?;
    expect(page.get_by_text("Saved command palette for \"work\"", true))
        .to_be_visible()
        .await?;
    Ok(())
}

async fn define_and_place_direct_text(page: &Page) -> Result<()> {
    page.locator(handles::COMMAND_PALETTE_ADD_ENTRY)
        .click(None)
        .await?;
    page.locator(handles::TERMINAL_ACTION_CREATE_TRIGGER)
        .click(None)
        .await?;
    page.locator(handles::TERMINAL_ACTION_LABEL)
        .fill("List files", None)
        .await?;
    page.locator(handles::TERMINAL_ACTION_TYPE_TEXT)
        .click(None)
        .await?;
    page.locator(handles::TERMINAL_ACTION_TEXT)
        .fill("ls -la", None)
        .await?;
    page.locator(handles::TERMINAL_ACTION_SUBMIT_TEXT)
        .click(None)
        .await?;
    page.locator(handles::TERMINAL_ACTION_CREATE)
        .click(None)
        .await?;

    expect(page.get_by_text("List files", true))
        .to_be_visible()
        .await?;
    expect(page.get_by_text("Shared / command", true))
        .to_be_visible()
        .await?;
    expect(page.get_by_text("2/6", true))
        .to_be_visible()
        .await?;
    Ok(())
}

async fn edit_shortcut(page: &Page) -> Result<()> {
    get_button(page, "Edit Git status").click(None).await?;
    expect(page.locator(handles::TERMINAL_ACTION_LABEL))
        .to_have_value("Git status")
        .await?;
    expect(page.locator(handles::TERMINAL_ACTION_COLOR))
        .to_have_value("#39a89f")
        .await?;
    page.locator(handles::TERMINAL_ACTION_COLOR)
        .fill("#123abc", None)
        .await?;
    page.locator(handles::TERMINAL_ACTION_LABEL)
        .fill("", None)
        .await?;
    page.locator(handles::TERMINAL_ACTION_ICON_SEARCH)
        .fill("scroll text", None)
        .await?;
    page.get_by_test_id(&handles::terminal_action_icon_option("scroll-text"))
        .click(None)
        .await?;

    page.locator(handles::TERMINAL_ACTION_KEY_COMBINATION)
        .click(None)
        .await?;
    let key_picker = dialog(page);
    key_picker
        .get_by_test_id(&format!(
            "{}-key-w",
            handles::TERMINAL_ACTION_KEY_COMBINATION.value()
        ))
        .click(None)
        .await?;
    get_button_within(&key_picker, "Alt").click(None).await?;
    key_picker
        .get_by_test_id(&format!(
            "{}-apply",
            handles::TERMINAL_ACTION_KEY_COMBINATION.value()
        ))
        .click(None)
        .await?;
    page.locator(handles::TERMINAL_ACTION_UPDATE)
        .click(None)
        .await?;

    let icon_only_action = get_button(page, "Edit Scroll Text");
    expect(icon_only_action.clone()).to_be_visible().await?;
    expect(icon_only_action)
        .not()
        .to_contain_text("Scroll Text")
        .await?;
    expect(page.get_by_text("Shared / Alt + W", true))
        .to_be_visible()
        .await?;

    Ok(())
}

async fn create_submenu(page: &Page) -> Result<()> {
    get_button(page, "Remove Settings").click(None).await?;
    page.locator(handles::COMMAND_PALETTE_ADD_ENTRY)
        .click(None)
        .await?;
    page.locator(handles::COMMAND_PALETTE_CREATE_SUBMENU)
        .click(None)
        .await?;
    page.locator(handles::COMMAND_PALETTE_SUBMENU_LABEL)
        .fill("Git tools", None)
        .await?;
    page.locator(handles::COMMAND_PALETTE_SUBMENU_ICON_SEARCH)
        .fill("folder tree", None)
        .await?;
    page.get_by_test_id(&handles::command_palette_submenu_icon_option("folder-tree"))
        .click(None)
        .await?;

    page.locator(handles::COMMAND_PALETTE_SUBMENU_FIRST_ENTRY)
        .click(None)
        .await?;
    get_button_within(&dialog(page), "Scroll Text")
        .click(None)
        .await?;
    page.locator(handles::COMMAND_PALETTE_SUBMENU_SUBMIT)
        .click(None)
        .await?;

    expect(page.get_by_text("Git tools", true))
        .to_be_visible()
        .await?;
    let icon_only_action = get_button(page, "Edit Scroll Text");
    expect(icon_only_action.clone()).to_be_visible().await?;
    expect(icon_only_action)
        .not()
        .to_contain_text("Scroll Text")
        .await?;
    expect(page.get_by_text("1/6", true))
        .to_be_visible()
        .await?;

    define_and_place_direct_text(page).await?;

    page.locator(handles::APP_BAR_NAVIGATION)
        .click(None)
        .await?;
    expect(page.get_by_text("2 entries", true))
        .to_be_visible()
        .await?;

    page.locator(handles::COMMAND_PALETTE_SAVE)
        .click(None)
        .await?;
    expect(page.get_by_text("Saved command palette for \"work\"", true))
        .to_be_visible()
        .await?;
    Ok(())
}

/// A user can persist icon-only shortcuts and direct-text actions inside a nested menu.
#[tokio::test]
async fn action_definitions_and_nested_placement_persist() -> Result<()> {
    let Some(spec) = Spec::start("command_palette_journey").await? else {
        return Ok(());
    };

    let outcome = async {
        let server = app::start(ServerOptions::default()).await?;
        let page = &spec.session.page;

        open_profile_command_palette(page, &server, true).await?;
        define_and_place_shortcut(page).await?;
        edit_shortcut(page).await?;
        create_submenu(page).await?;
        open_profile_command_palette(page, &server, false).await?;

        get_button(page, "Open Git tools").click(None).await?;
        let icon_only_action = get_button(page, "Edit Scroll Text");
        expect(icon_only_action.clone()).to_be_visible().await?;
        expect(icon_only_action)
            .not()
            .to_contain_text("Scroll Text")
            .await?;
        expect(page.get_by_text("Shared / Alt + W", true))
            .to_be_visible()
            .await?;
        expect(page.get_by_text("List files", true))
            .to_be_visible()
            .await?;
        expect(page.get_by_text("Shared / command", true))
            .to_be_visible()
            .await?;

        get_button(page, "Edit Scroll Text").click(None).await?;
        expect(page.locator(handles::TERMINAL_ACTION_COLOR))
            .to_have_value("#123abc")
            .await?;
        get_button(page, "Use theme color").click(None).await?;
        page.locator(handles::TERMINAL_ACTION_UPDATE)
            .click(None)
            .await?;
        get_button(page, "Edit Scroll Text").click(None).await?;
        expect(get_button(page, "Use theme color"))
            .to_have_attribute("aria-pressed", "true")
            .await?;
        get_button(page, "Cancel").click(None).await?;

        get_button(page, "Edit List files").click(None).await?;
        expect(page.locator(handles::APP_BAR_TITLE))
            .to_have_text("Edit shared action")
            .await?;
        expect(page.locator(handles::TERMINAL_ACTION_TYPE_TEXT))
            .to_have_attribute("aria-pressed", "true")
            .await?;
        expect(page.locator(handles::TERMINAL_ACTION_TEXT))
            .to_have_value("ls -la")
            .await?;
        expect(
            page.locator(handles::TERMINAL_ACTION_SUBMIT_TEXT)
                .locator("input"),
        )
        .to_be_checked()
        .await?;
        page.locator(handles::TERMINAL_ACTION_SUBMIT_TEXT)
            .scroll_into_view_if_needed()
            .await?;
        Ok(())
    }
    .await;

    spec.finish(outcome).await
}

async fn open_colored_terminal_action(
    page: &Page,
    server: &app::ServerProcess,
    label: &str,
) -> Result<()> {
    server.authorize(page).await?;
    page.goto(&server.origin(), None).await?;
    page.locator(handles::session_button("colors_work"))
        .click(None)
        .await?;
    expect(page.locator(handles::TERM_HOST))
        .to_be_visible()
        .await?;
    let keybar_action = get_button_within(&page.locator(handles::TERMINAL_KEYBAR), label);
    expect(keybar_action.clone()).to_be_visible().await?;
    keybar_action.scroll_into_view_if_needed().await?;
    page.locator(handles::TERMINAL_COMMAND_PALETTE)
        .click(None)
        .await?;
    expect(get_button_within(
        &get_group(page, "Command palette actions"),
        label,
    ))
    .to_be_visible()
    .await?;
    Ok(())
}

#[tokio::test]
async fn colored_actions_reach_the_terminal_palette_and_keybar() -> Result<()> {
    let Some(spec) = Spec::start("action_appearance_journey").await? else {
        return Ok(());
    };
    let workspace = tempfile::tempdir()?;
    let server = app::start(ServerOptions::tracked_profile(
        "work",
        vec![TrackedProjectSeed::new(
            workspace.path(),
            "CLR",
            "colors",
            "colors_work",
        )],
        ProfileFileFilterSeed::ProfileProjects,
    )?)
    .await?;
    let outcome = async {
        let page = &spec.session.page;
        open_profile_command_palette(page, &server, false).await?;
        define_and_place_shortcut(page).await?;
        page.locator(handles::APP_BAR_NAVIGATION)
            .click(None)
            .await?;
        page.locator(handles::PROFILE_KEYBAR_ROW)
            .click(None)
            .await?;
        page.locator(handles::PROFILE_KEYBAR_ADD_ACTION)
            .click(None)
            .await?;
        get_button_within(&dialog(page), "Git status")
            .click(None)
            .await?;
        page.locator(handles::PROFILE_KEYBAR_SAVE)
            .click(None)
            .await?;
        expect(page.get_by_text("Saved keybar for \"work\"", true))
            .to_be_visible()
            .await?;

        open_colored_terminal_action(page, &server, "Git status").await?;
        mimux_e2e::evidence::Recording::new(&spec.session, "action_colors_labeled_mobile")
            .finish(true)
            .await?;

        open_profile_command_palette(page, &server, false).await?;
        get_button(page, "Edit Git status").click(None).await?;
        expect(page.locator(handles::TERMINAL_ACTION_COLOR))
            .to_have_value("#39a89f")
            .await?;
        page.locator(handles::TERMINAL_ACTION_LABEL)
            .fill("", None)
            .await?;
        get_button(page, "Pink").click(None).await?;
        mimux_e2e::evidence::Recording::new(&spec.session, "action_color_picker")
            .finish(true)
            .await?;
        page.locator(handles::TERMINAL_ACTION_UPDATE)
            .click(None)
            .await?;
        expect(get_button(page, "Edit Git branch"))
            .to_be_visible()
            .await?;
        open_colored_terminal_action(page, &server, "Git branch").await?;
        expect(get_button_within(
            &page.locator(handles::TERMINAL_KEYBAR),
            "Git branch",
        ))
        .to_have_text("")
        .await?;
        mimux_e2e::evidence::Recording::new(&spec.session, "action_colors_icon_only_mobile")
            .finish(true)
            .await?;
        page.set_viewport_size(Viewport {
            width: 1280,
            height: 900,
        })
        .await?;
        expect(get_button_within(
            &get_group(page, "Command palette actions"),
            "Git branch",
        ))
        .to_be_visible()
        .await?;
        Ok(())
    }
    .await;
    spec.finish(outcome).await
}
