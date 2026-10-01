//! Browser journey setup, interaction helpers, and evidence capture.

use anyhow::{Context as _, Result, ensure};
use mimux_e2e::handles;
use playwright_rs::{
    expect,
    protocol::{AriaRole, FilterOptions, GetByRoleOptions, Locator, Page},
};

#[derive(Clone, Copy)]
pub enum TerminalSwipeDirection {
    Left,
    Right,
    Up,
}

#[derive(Clone, Copy)]
struct TerminalPointerPosition {
    x: f64,
    y: f64,
}

/// Narrows `locator` to elements containing `text`.
#[must_use]
pub fn filter_has_text(locator: &Locator, text: &str) -> Locator {
    locator.filter(FilterOptions::default().has_text(text))
}

/// The button carrying the accessible name `name`.
#[must_use]
pub fn get_button(page: &Page, name: &str) -> Locator {
    page.get_by_role(AriaRole::Button, Some(named_exactly(name)))
}

/// The tab carrying the accessible name `name`.
#[must_use]
pub fn get_tab(page: &Page, name: &str) -> Locator {
    page.get_by_role(AriaRole::Tab, Some(named_exactly(name)))
}

/// The group carrying the accessible name `name`.
#[must_use]
pub fn get_group(page: &Page, name: &str) -> Locator {
    page.get_by_role(AriaRole::Group, Some(named_exactly(name)))
}

/// The button carrying the accessible name `name`, searched only inside
/// `scope`.
#[must_use]
pub fn get_button_within(scope: &Locator, name: &str) -> Locator {
    scope.get_by_role(AriaRole::Button, Some(named_exactly(name)))
}

/// Opens or closes a `<details>` disclosure, clicking its summary only when its state differs,
/// then waits for the requested state.
///
/// # Errors
///
/// Returns an error when the disclosure is missing or does not reach the requested state.
pub async fn set_disclosure_open(disclosure: &Locator, open: bool) -> Result<()> {
    if disclosure.get_attribute("open").await?.is_some() != open {
        disclosure.locator("summary").click(None).await?;
    }
    let state = expect(disclosure.clone());
    if open {
        state.to_have_attribute("open", "").await?;
    } else {
        state.not().to_have_attribute("open", "").await?;
    }
    Ok(())
}

/// The page's dialog, wherever it portals to.
#[must_use]
pub fn dialog(page: &Page) -> Locator {
    page.locator(handles::ANY_DIALOG)
}

/// Selects a named dialog when several surfaces are open or finishing an exit.
#[must_use]
pub fn get_dialog(page: &Page, name: &str) -> Locator {
    page.get_by_role(AriaRole::Dialog, Some(named_exactly(name)))
}

/// Swipes across the middle of the active terminal host.
///
/// # Errors
///
/// Returns an error when the active host has no usable layout box or the browser rejects the touch
/// sequence.
pub async fn swipe_terminal(page: &Page, direction: TerminalSwipeDirection) -> Result<()> {
    let terminal_host = page.locator(handles::TERM_HOST);
    let layout = terminal_host
        .bounding_box()
        .await?
        .context("active terminal host has no layout box")?;
    ensure!(
        layout.width > 0.0 && layout.height > 0.0,
        "active terminal host has zero-sized layout"
    );
    let position = |x, y| TerminalPointerPosition {
        x: layout.x + layout.width * x,
        y: layout.y + layout.height * y,
    };
    let (start, end) = match direction {
        TerminalSwipeDirection::Left => (position(0.8, 0.5), position(0.2, 0.5)),
        TerminalSwipeDirection::Right => (position(0.2, 0.5), position(0.8, 0.5)),
        TerminalSwipeDirection::Up => (position(0.5, 0.8), position(0.5, 0.2)),
    };
    dispatch_touch_pointer(&terminal_host, "pointerdown", 1, true, start, 1).await?;
    dispatch_touch_pointer(&terminal_host, "pointermove", 1, true, end, 1).await?;
    dispatch_touch_pointer(&terminal_host, "pointerup", 1, true, end, 0).await
}

/// Taps the middle of the active terminal host with a touch pointer.
///
/// # Errors
///
/// Returns an error when the active host has no usable layout box or the browser rejects the
/// pointer sequence.
pub async fn tap_terminal(page: &Page) -> Result<()> {
    let terminal_host = page.locator(mimux_e2e::handles::TERM_HOST);
    let layout = terminal_host
        .bounding_box()
        .await?
        .context("active terminal host has no layout box")?;
    ensure!(
        layout.width > 0.0 && layout.height > 0.0,
        "active terminal host has zero-sized layout"
    );
    let position = TerminalPointerPosition {
        x: layout.x + layout.width * 0.5,
        y: layout.y + layout.height * 0.5,
    };
    dispatch_touch_pointer(&terminal_host, "pointerdown", 1, true, position, 1).await?;
    dispatch_touch_pointer(&terminal_host, "pointerup", 1, true, position, 0).await
}

async fn dispatch_touch_pointer(
    target: &Locator,
    event_type: &str,
    pointer_id: i32,
    primary: bool,
    position: TerminalPointerPosition,
    buttons: i32,
) -> Result<()> {
    target
        .dispatch_event(
            event_type,
            Some(serde_json::json!({
                "bubbles": true,
                "cancelable": true,
                "pointerId": pointer_id,
                "isPrimary": primary,
                "button": 0,
                "buttons": buttons,
                "pointerType": "touch",
                "clientX": position.x,
                "clientY": position.y,
            })),
        )
        .await?;
    Ok(())
}

fn named_exactly(name: &str) -> GetByRoleOptions {
    GetByRoleOptions::default().name(name).exact(true)
}

/// Waits for the active terminal to become interactive, then moves focus to xterm's helper
/// textarea, which owns terminal input.
///
/// # Errors
///
/// Returns an error when the terminal does not become interactive or the textarea refuses focus.
pub async fn focus_terminal(page: &Page) -> Result<()> {
    expect(page.locator(handles::TERMINAL_KEYBAR))
        .to_be_visible()
        .await?;
    let textarea = page.locator(handles::XTERM_HELPER_TEXTAREA);
    textarea.focus().await?;
    expect(textarea).to_be_focused().await?;
    Ok(())
}

/// Waits for `session_name` to own input, then focuses its xterm textarea.
///
/// # Errors
///
/// Returns an error when the terminal does not become interactive or its textarea refuses focus.
pub async fn focus_terminal_session(page: &Page, session_name: &str) -> Result<()> {
    expect(page.locator(handles::TERMINAL_KEYBAR))
        .to_be_visible()
        .await?;
    let textarea = page.locator(handles::xterm_helper_textarea(session_name));
    textarea.focus().await?;
    expect(textarea).to_be_focused().await?;
    Ok(())
}

/// Reads `attribute` from every element `locator` matches, in document order.
///
/// # Errors
///
/// Returns an error when the locator lookup or attribute read fails.
pub async fn attribute_values(locator: &Locator, attribute: &str) -> Result<Vec<String>> {
    let mut values = Vec::new();
    for element in locator.all().await? {
        values.push(element.get_attribute(attribute).await?.unwrap_or_default());
    }
    Ok(values)
}

pub(crate) async fn terminal_built_in_action_ids(
    client: &mimux_client::MimuxClient,
) -> anyhow::Result<std::collections::HashMap<i32, i64>> {
    use mimux_wire::pb::{ListTerminalActionsRequest, terminal_action_definition::Value};
    let actions = client
        .terminal_actions()
        .list_terminal_actions(mimux_client::request(ListTerminalActionsRequest {}))
        .await?
        .into_inner()
        .actions;
    Ok(actions
        .into_iter()
        .filter_map(|action| match action.configuration?.definition?.value? {
            Value::BuiltIn(behavior) => Some((behavior, action.terminal_action_id)),
            _ => None,
        })
        .collect())
}

/// Resolves the user's default setup for runtime fixtures.
pub async fn default_terminal_layout(
    client: &mimux_client::MimuxClient,
) -> Result<mimux_wire::pb::TerminalLayoutConfiguration> {
    let catalog = client
        .terminal_actions()
        .get_terminal_layouts(mimux_client::request(
            mimux_wire::pb::GetTerminalLayoutsRequest {},
        ))
        .await?
        .into_inner();
    catalog
        .layouts
        .into_iter()
        .find(|layout| layout.terminal_layout_id == catalog.default_terminal_layout_id)
        .and_then(|layout| layout.configuration)
        .context("default terminal layout is missing")
}

/// Names the default setups for editor journeys without changing the active layout.
pub async fn name_default_terminal_setups(
    server: &mimux_e2e::app::ServerProcess,
    title: &str,
) -> Result<()> {
    use mimux_client::request;
    use mimux_wire::pb;
    let client = server.client().await?;
    let layout = default_terminal_layout(&client).await?;
    let mut graph = client
        .terminal_actions()
        .get_command_palette_menu_graph(request(pb::GetCommandPaletteMenuGraphRequest {
            cmd_palette_menu_id: layout.cmd_palette_menu_id,
        }))
        .await?
        .into_inner()
        .command_palette
        .context("menu missing")?;
    graph
        .menus
        .iter_mut()
        .find(|menu| menu.command_palette_menu_id == graph.root_command_palette_menu_id)
        .context("root menu missing")?
        .label = title.to_owned();
    client
        .terminal_actions()
        .replace_command_palette_menu_graph(request(pb::ReplaceCommandPaletteMenuGraphRequest {
            cmd_palette_menu_id: layout.cmd_palette_menu_id,
            root_command_palette_menu_id: graph.root_command_palette_menu_id,
            menus: graph.menus,
        }))
        .await?;
    let keybar = client
        .terminal_actions()
        .get_terminal_keybar(request(pb::GetTerminalKeybarRequest {
            terminal_keybar_id: layout.terminal_keybar_id,
        }))
        .await?
        .into_inner()
        .keybar
        .context("keybar missing")?;
    client
        .terminal_actions()
        .replace_terminal_keybar(request(pb::ReplaceTerminalKeybarRequest {
            terminal_keybar_id: layout.terminal_keybar_id,
            title: Some(title.to_owned()),
            actions: keybar.actions,
        }))
        .await?;
    Ok(())
}

/// Captures phone and desktop evidence when requested, then restores the phone viewport.
///
/// # Errors
/// Returns viewport, geometry, or screenshot failures.
pub async fn capture_form_viewports(page: &Page, name: &str) -> Result<()> {
    use mimux_e2e::{
        browser::{Engine, PHONE_VIEWPORT},
        evidence::{self, Recording},
    };
    use playwright_rs::protocol::Viewport;
    if evidence::requested() {
        expect(page.locator(".ui-toast")).to_have_count(0).await?;
        for (size, viewport) in [
            ("phone", PHONE_VIEWPORT),
            (
                "desktop",
                Viewport {
                    width: 1280,
                    height: 800,
                },
            ),
        ] {
            page.set_viewport_size(viewport.clone()).await?;
            let header = page
                .locator(handles::APP_BAR_TITLE)
                .bounding_box()
                .await?
                .context("form header bounds")?;
            ensure!(
                header.y >= 0.0
                    && header.x >= 0.0
                    && header.x + header.width <= f64::from(viewport.width) + 1.0,
                "form header left the viewport: {header:?}"
            );
            Recording::new(Engine::from_env()?, &format!("{name}_{size}"))?
                .finish(page, true)
                .await?;
        }
        page.set_viewport_size(PHONE_VIEWPORT).await?;
    }
    Ok(())
}

/// Opens the shared layout library; contextual entry is covered by the workspace journey.
pub async fn open_layout_workspace(
    page: &Page,
    server: &mimux_e2e::app::ServerProcess,
) -> Result<()> {
    server.authorize(page).await?;
    page.goto(&server.url("/settings/terminal/layout"), None)
        .await?;
    Ok(())
}

/// Opens a setup catalog from the workspace's management menu.
pub async fn open_layout_management(page: &Page, row: &str) -> Result<()> {
    page.get_by_test_id("layout-workspace-manage")
        .click(None)
        .await?;
    page.get_by_test_id(row).click(None).await?;
    Ok(())
}

/// Creates a command from the open action chooser.
pub async fn create_text_action(page: &Page, label: &str, command: &str) -> Result<()> {
    dialog(page)
        .locator(handles::TERMINAL_ACTION_CREATE_TRIGGER)
        .click(None)
        .await?;
    page.locator(handles::TERMINAL_ACTION_LABEL)
        .fill(label, None)
        .await?;
    page.locator(handles::TERMINAL_ACTION_TYPE_TEXT)
        .click(None)
        .await?;
    page.locator(handles::TERMINAL_ACTION_TEXT)
        .fill(command, None)
        .await?;
    page.locator(handles::TERMINAL_ACTION_SUBMIT_TEXT)
        .click(None)
        .await?;
    page.locator(handles::TERMINAL_ACTION_CREATE)
        .click(None)
        .await?;
    expect(page.locator(handles::TERMINAL_ACTION_LABEL))
        .to_be_hidden()
        .await?;
    Ok(())
}

/// Waits for the setup save to finish before the journey leaves its editor.
pub async fn save_setup(page: &Page, test_id: &str) -> Result<()> {
    let save = page.get_by_test_id(test_id);
    save.click(None).await?;
    expect(save.clone())
        .to_have_attribute("aria-busy", "false")
        .await?;
    expect(save).to_be_disabled().await?;
    Ok(())
}
