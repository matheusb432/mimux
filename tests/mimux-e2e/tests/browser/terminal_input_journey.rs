//! Mobile terminal input, command actions, and session closure.

use std::time::Duration;

use anyhow::{Result, anyhow};
use mimux_client::{MimuxClient, request};
use mimux_e2e::{
    app::{self, ProfileFileFilterSeed, ServerOptions, TrackedProjectSeed},
    console, handles,
    spec::Spec,
    terminal,
};
use mimux_wire::pb::{
    CommandPaletteMenu, CommandPaletteMenuTarget, CreateTerminalActionRequest,
    ReplaceCommandPaletteMenuGraphRequest, ReplaceTerminalKeybarRequest,
    TerminalActionConfiguration, TerminalActionDefinition, TerminalBuiltInAction,
    command_palette_menu_target, terminal_action_definition,
};
use playwright_rs::{
    expect, expect_page,
    protocol::{Page, SelectOption},
};

use crate::support::{
    TerminalSwipeDirection, dialog, focus_terminal, get_button, get_button_within, get_group,
    swipe_terminal, tap_terminal,
};

const PALETTE_COMMAND: &str = "printf 'palette-action-marker\\n'";
const TYPED_COMMAND: &str = "printf 'typed-marker\\n'";
const MOBILE_SESSION_NAME: &str = "mobile_work";
const ARROW_PROBE: &str = "arrow-position";
const ARROW_KEYS_PROBE: &str = "arrow-keys";
const DPAD_HOLD_PROBE: &str = "dpad-repeat";

#[derive(Clone, Copy)]
enum JoystickControl {
    Keyboard,
    Scroll,
}

#[derive(Clone, Copy)]
enum JoystickDrag {
    DiagonalUpLeft,
    Up,
}

impl JoystickDrag {
    fn control(self) -> JoystickControl {
        match self {
            Self::DiagonalUpLeft => JoystickControl::Keyboard,
            Self::Up => JoystickControl::Scroll,
        }
    }

    fn offset(self) -> PointerPosition {
        match self {
            Self::DiagonalUpLeft => PointerPosition { x: -40.0, y: -40.0 },
            Self::Up => PointerPosition { x: 0.0, y: -40.0 },
        }
    }
}

#[derive(Clone, Copy)]
struct PointerPosition {
    x: f64,
    y: f64,
}

impl JoystickControl {
    fn label(self) -> &'static str {
        match self {
            Self::Keyboard => "Keyboard joystick",
            Self::Scroll => "Scroll joystick",
        }
    }
}

fn joystick(page: &Page, control: JoystickControl) -> playwright_rs::protocol::Locator {
    match control {
        JoystickControl::Keyboard => page.locator(handles::TERMINAL_KEYBOARD_JOYSTICK),
        JoystickControl::Scroll => page.locator(handles::TERMINAL_SCROLL_JOYSTICK),
    }
}

async fn drag_joystick(page: &Page, drag: JoystickDrag) -> Result<()> {
    let control = drag.control();
    let handle = joystick(page, control);
    let layout = handle
        .bounding_box()
        .await?
        .ok_or_else(|| anyhow!("{} has no layout box", control.label()))?;
    let start = PointerPosition {
        x: layout.x + layout.width / 2.0,
        y: layout.y + layout.height / 2.0,
    };
    let offset = drag.offset();
    let end = PointerPosition {
        x: start.x + offset.x,
        y: start.y + offset.y,
    };
    let event = |position: PointerPosition, buttons| {
        serde_json::json!({
            "bubbles": true,
            "cancelable": true,
            "pointerId": 1,
            "isPrimary": true,
            "button": 0,
            "buttons": buttons,
            "pointerType": "touch",
            "clientX": position.x,
            "clientY": position.y,
        })
    };

    handle
        .dispatch_event("pointerdown", Some(event(start, 1)))
        .await?;
    handle
        .dispatch_event("pointermove", Some(event(end, 1)))
        .await?;
    tokio::time::sleep(Duration::from_millis(250)).await;
    handle
        .dispatch_event("pointerup", Some(event(end, 0)))
        .await?;
    Ok(())
}

async fn use_keyboard_joystick(page: &Page) -> Result<()> {
    let keyboard_joystick = joystick(page, JoystickControl::Keyboard);
    let focus_guard = page.locator(handles::TERMINAL_COMMAND_PALETTE);
    expect(keyboard_joystick.clone()).to_be_visible().await?;
    focus_terminal(page).await?;
    page.keyboard().type_text(ARROW_PROBE, None).await?;
    terminal::expect_output_contains(page, ARROW_PROBE).await?;

    focus_guard.focus().await?;
    keyboard_joystick.tap(None).await?;
    expect(focus_guard.clone()).to_be_focused().await?;
    drag_joystick(page, JoystickDrag::DiagonalUpLeft).await?;
    terminal::expect_output_contains(page, "arrow-position^[[A").await?;
    expect(focus_guard).to_be_focused().await?;

    focus_terminal(page).await?;
    page.keyboard().press("Control+U", None).await?;
    Ok(())
}

async fn configure_directional_controls(page: &Page) -> Result<()> {
    terminal::open_controls(page).await?;
    get_button(page, "Project").click(None).await?;
    page.get_by_label("Section", true)
        .select_option(SelectOption::Value("terminal".into()), None)
        .await?;
    get_button(page, "Edit layout").click(None).await?;
    crate::support::get_tab(page, "Controls")
        .click(None)
        .await?;
    get_button(page, "Arrange controls").click(None).await?;
    get_button(page, "Move Keyboard joystick")
        .click(None)
        .await?;
    get_button(page, "Settings").click(None).await?;
    get_button(page, "Remove Keyboard joystick")
        .click(None)
        .await?;
    get_button(page, "Add control").click(None).await?;
    get_button(page, "Keyboard D-pad").click(None).await?;
    get_button(page, "Add control").click(None).await?;
    get_button(page, "Arrow keys").click(None).await?;
    get_button(page, "Restore positions").click(None).await?;
    let arranger = crate::support::get_dialog(page, "Default controls");
    let save = get_button_within(&arranger, "Save both keyboard variants");
    save.click(None).await?;
    expect(save).to_be_disabled().await?;
    get_button_within(&arranger, "Back").click(None).await?;
    get_button_within(&crate::support::get_dialog(page, "Terminal layout"), "Back")
        .click(None)
        .await?;
    terminal::open_controls(page).await?;
    get_button(page, "Terminal").click(None).await?;
    expect(page.locator(handles::TERM_HOST))
        .to_be_visible()
        .await?;
    Ok(())
}

async fn use_arrow_keys(page: &Page) -> Result<()> {
    let arrow_keys = page.locator(handles::TERMINAL_ARROW_KEYS);
    let focus_guard = page.locator(handles::TERMINAL_COMMAND_PALETTE);
    expect(arrow_keys.clone()).to_be_visible().await?;

    focus_terminal(page).await?;
    page.keyboard().type_text(ARROW_KEYS_PROBE, None).await?;
    terminal::expect_output_contains(page, ARROW_KEYS_PROBE).await?;
    focus_guard.focus().await?;
    get_button_within(&arrow_keys, "Move right")
        .tap(None)
        .await?;
    terminal::expect_output_contains(page, "arrow-keys^[[C").await?;
    expect(focus_guard).to_be_focused().await?;

    focus_terminal(page).await?;
    page.keyboard().press("Control+U", None).await?;
    Ok(())
}

async fn hold_dpad_direction_after_pointer_leave(page: &Page, label: &str) -> Result<()> {
    let dpad = page.locator(handles::TERMINAL_KEYBOARD_DPAD);
    let button = get_button_within(&dpad, label);
    let layout = button
        .bounding_box()
        .await?
        .ok_or_else(|| anyhow!("{label} D-pad button has no layout box"))?;
    let center = PointerPosition {
        x: layout.x + layout.width / 2.0,
        y: layout.y + layout.height / 2.0,
    };
    let event = |buttons| {
        serde_json::json!({
            "bubbles": true,
            "cancelable": true,
            "pointerId": 2,
            "isPrimary": true,
            "button": 0,
            "buttons": buttons,
            "pointerType": "touch",
            "clientX": center.x,
            "clientY": center.y,
        })
    };

    button.dispatch_event("pointerdown", Some(event(1))).await?;
    button
        .dispatch_event("pointerleave", Some(event(1)))
        .await?;
    tokio::time::sleep(Duration::from_millis(260)).await;
    button.dispatch_event("pointerup", Some(event(0))).await?;
    Ok(())
}

async fn use_keyboard_dpad(page: &Page) -> Result<()> {
    let dpad = page.locator(handles::TERMINAL_KEYBOARD_DPAD);
    let focus_guard = page.locator(handles::TERMINAL_COMMAND_PALETTE);
    expect(dpad.clone()).to_be_visible().await?;
    expect(joystick(page, JoystickControl::Keyboard))
        .to_have_count(0)
        .await?;

    focus_terminal(page).await?;
    page.keyboard().type_text(DPAD_HOLD_PROBE, None).await?;
    terminal::expect_output_contains(page, DPAD_HOLD_PROBE).await?;
    focus_guard.focus().await?;
    get_button_within(&dpad, "Move right").tap(None).await?;
    expect(focus_guard.clone()).to_be_focused().await?;
    hold_dpad_direction_after_pointer_leave(page, "Move up").await?;
    terminal::expect_output_contains(page, "dpad-repeat^[[C^[[A^[[A").await?;
    expect(focus_guard).to_be_focused().await?;

    focus_terminal(page).await?;
    page.keyboard().press("Control+U", None).await?;
    Ok(())
}

async fn use_keybar_without_restoring_terminal_focus(page: &Page, action_id: i64) -> Result<()> {
    let focus_guard = page.locator(handles::TERMINAL_COMMAND_PALETTE);
    let escape_key = page.get_by_test_id(&handles::terminal_key("Esc"));
    let control_key = page.get_by_test_id(&handles::terminal_key("Ctrl"));
    let up_key = page.get_by_test_id(&handles::terminal_key("\u{2191}"));
    let custom_action = page.get_by_test_id(&handles::terminal_keybar_action(&format!(
        "action:{action_id}"
    )));

    focus_guard.focus().await?;
    escape_key.tap(None).await?;
    expect(focus_guard.clone()).to_be_focused().await?;

    focus_terminal(page).await?;
    page.keyboard().type_text("modified-arrow", None).await?;
    terminal::expect_output_contains(page, "modified-arrow").await?;
    focus_guard.focus().await?;

    control_key.tap(None).await?;
    expect(control_key.clone())
        .to_have_attribute("aria-pressed", "true")
        .await?;
    custom_action.tap(None).await?;
    expect(control_key.clone())
        .to_have_attribute("aria-pressed", "true")
        .await?;
    up_key.tap(None).await?;
    let modified_arrow = format!("modified-arrow{PALETTE_COMMAND}^[[1;5A");
    terminal::expect_output_contains(page, &modified_arrow).await?;
    expect(control_key.clone())
        .to_have_attribute("aria-pressed", "false")
        .await?;
    expect(focus_guard.clone()).to_be_focused().await?;

    up_key.click(None).await?;
    up_key.focus().await?;
    page.keyboard().press("Enter", None).await?;
    page.keyboard().press("Space", None).await?;
    focus_terminal(page).await?;
    page.keyboard()
        .type_text("keyboard-activation", None)
        .await?;
    terminal::expect_output_contains(
        page,
        &format!("{modified_arrow}^[[A^[[A^[[Akeyboard-activation"),
    )
    .await?;

    control_key.tap(None).await?;
    focus_terminal(page).await?;
    page.keyboard().type_text("l", None).await?;
    expect(control_key)
        .to_have_attribute("aria-pressed", "false")
        .await?;
    Ok(())
}

async fn create_text_action(client: &MimuxClient, label: &str, submit: bool) -> Result<i64> {
    Ok(client
        .terminal_actions()
        .create_terminal_action(request(CreateTerminalActionRequest {
            configuration: Some(TerminalActionConfiguration {
                appearance: Some(mimux_wire::pb::TerminalActionAppearance {
                    label: Some(label.to_owned()),
                    icon: "terminal".to_owned(),
                    color: None,
                }),
                definition: Some(TerminalActionDefinition {
                    value: Some(terminal_action_definition::Value::Text(
                        mimux_wire::pb::TerminalTextAction {
                            text: PALETTE_COMMAND.to_owned(),
                            submit,
                        },
                    )),
                }),
            }),
        }))
        .await?
        .into_inner()
        .terminal_action_id)
}

async fn configure_nested_command_palette(server: &app::ServerProcess) -> Result<i64> {
    let client = server.client().await?;
    let layout = crate::support::default_terminal_layout(&client).await?;
    let cmd_palette_menu_id = layout.cmd_palette_menu_id;
    let terminal_keybar_id = layout.terminal_keybar_id;
    let built_ins = crate::support::terminal_built_in_action_ids(&client).await?;
    let palette_action_id = create_text_action(&client, "Palette command", true).await?;
    let keybar_action_id = create_text_action(&client, "Palette text", false).await?;

    client
        .terminal_actions()
        .replace_command_palette_menu_graph(request(ReplaceCommandPaletteMenuGraphRequest {
            cmd_palette_menu_id,
            root_command_palette_menu_id: 1,
            menus: vec![
                CommandPaletteMenu {
                    command_palette_menu_id: 1,
                    label: "Main".to_owned(),
                    icon: "circle-dot".to_owned(),
                    entries: vec![
                        menu_target(command_palette_menu_target::Value::CommandPaletteMenuId(2)),
                        menu_target(command_palette_menu_target::Value::TerminalActionId(
                            palette_action_id,
                        )),
                    ],
                },
                CommandPaletteMenu {
                    command_palette_menu_id: 2,
                    label: "Terminal actions".to_owned(),
                    icon: "terminal".to_owned(),
                    entries: [
                        TerminalBuiltInAction::OpenTerminalPicker,
                        TerminalBuiltInAction::PasteClipboard,
                        TerminalBuiltInAction::BeginSelection,
                        TerminalBuiltInAction::OpenSettings,
                        TerminalBuiltInAction::CycleTheme,
                    ]
                    .into_iter()
                    .map(|action| {
                        menu_target(command_palette_menu_target::Value::TerminalActionId(
                            built_ins[&(action as i32)],
                        ))
                    })
                    .collect(),
                },
            ],
        }))
        .await?;
    let mut keybar_actions = [
        TerminalBuiltInAction::Escape,
        TerminalBuiltInAction::Tab,
        TerminalBuiltInAction::Control,
        TerminalBuiltInAction::Alt,
        TerminalBuiltInAction::Interrupt,
        TerminalBuiltInAction::Backspace,
        TerminalBuiltInAction::Left,
        TerminalBuiltInAction::Up,
        TerminalBuiltInAction::Down,
        TerminalBuiltInAction::Right,
        TerminalBuiltInAction::Home,
        TerminalBuiltInAction::End,
    ]
    .into_iter()
    .map(|action| built_ins[&(action as i32)])
    .collect::<Vec<_>>();
    keybar_actions.push(keybar_action_id);
    client
        .terminal_actions()
        .replace_terminal_keybar(request(ReplaceTerminalKeybarRequest {
            terminal_keybar_id,
            title: None,
            actions: keybar_actions,
        }))
        .await?;
    Ok(keybar_action_id)
}

fn menu_target(value: command_palette_menu_target::Value) -> CommandPaletteMenuTarget {
    CommandPaletteMenuTarget { value: Some(value) }
}

async fn use_nested_command_palette(page: &Page) -> Result<()> {
    focus_terminal(page).await?;
    let palette_trigger = page.locator(handles::TERMINAL_COMMAND_PALETTE);
    palette_trigger.tap(None).await?;
    let palette_actions = get_group(page, "Command palette actions");
    get_button_within(&palette_actions, "Palette command")
        .tap(None)
        .await?;
    expect(palette_trigger.clone())
        .to_have_attribute("aria-expanded", "false")
        .await?;
    terminal::expect_output_contains(page, "palette-action-marker").await?;

    palette_trigger.tap(None).await?;
    get_button(page, "Terminal actions").tap(None).await?;
    expect(get_button(page, "Paste clipboard"))
        .to_be_visible()
        .await?;
    get_button_within(&dialog(page), "Back").tap(None).await?;
    expect(get_button(page, "Terminal actions"))
        .to_be_visible()
        .await?;
    get_button_within(&dialog(page), "Close").tap(None).await?;
    Ok(())
}

async fn tap_terminal_and_focus_keyboard(page: &Page) -> Result<()> {
    let palette_trigger = page.locator(handles::TERMINAL_COMMAND_PALETTE);
    palette_trigger.focus().await?;
    expect(palette_trigger).to_be_focused().await?;
    tap_terminal(page).await?;
    expect(page.locator(handles::XTERM_HELPER_TEXTAREA))
        .to_be_focused()
        .await?;
    Ok(())
}

async fn scroll_terminal_with_joystick_and_swipe(page: &Page) -> Result<()> {
    let rows = terminal::rows(page);
    let current = rows.text_content().await?.unwrap_or_default();
    drag_joystick(page, JoystickDrag::Up).await?;
    expect(rows.clone()).not().to_have_text(&current).await?;
    swipe_terminal(page, TerminalSwipeDirection::Up).await?;
    terminal::expect_output_contains(page, "typed-marker").await
}

/// A user can open a tmux session, use mobile input controls, invoke commands, and close it.
#[tokio::test]
async fn user_operates_and_closes_a_mobile_tmux_session() -> Result<()> {
    let workspace = tempfile::tempdir()?;
    let project_path = workspace.path().join("mobile");
    std::fs::create_dir(&project_path)?;
    let options = ServerOptions::tracked_profile(
        "work",
        vec![TrackedProjectSeed::new(
            &project_path,
            "MOB",
            "mobile",
            MOBILE_SESSION_NAME,
        )],
        ProfileFileFilterSeed::ProfileProjects,
    )?;
    let spec = Spec::start("terminal_input_journey", options).await?;
    let outcome = async {
        let server = &spec.server;
        let shared_action_id = configure_nested_command_palette(server).await?;
        let page = &spec.session.page;
        let errors = console::capture_errors(page).await?;

        server.authorize(page).await?;

        page.goto(&server.origin(), None).await?;
        expect(get_button(page, "Projects")).to_be_visible().await?;

        page.locator(handles::session_button(MOBILE_SESSION_NAME))
            .click(None)
            .await?;
        expect(page.locator(handles::TERM_HOST))
            .to_be_visible()
            .await?;
        expect(page.get_by_test_id(&handles::terminal_key("Ctrl")))
            .to_be_visible()
            .await?;

        tap_terminal_and_focus_keyboard(page).await?;

        use_nested_command_palette(page).await?;

        use_keybar_without_restoring_terminal_focus(page, shared_action_id).await?;

        use_keyboard_joystick(page).await?;
        configure_directional_controls(page).await?;
        use_keyboard_dpad(page).await?;
        use_arrow_keys(page).await?;

        page.keyboard()
            .type_text(&"side-scroll\n".repeat(50), None)
            .await?;
        page.keyboard().type_text(TYPED_COMMAND, None).await?;
        page.keyboard().press("Enter", None).await?;
        terminal::expect_output_contains(page, "typed-marker").await?;

        scroll_terminal_with_joystick_and_swipe(page).await?;

        for viewport in [
            playwright_rs::protocol::Viewport {
                width: 896,
                height: 414,
            },
            mimux_e2e::browser::PHONE_VIEWPORT,
        ] {
            page.set_viewport_size(viewport).await?;
            focus_terminal(page).await?;
            terminal::open_controls(page).await?;
            expect(get_button(page, MOBILE_SESSION_NAME))
                .to_be_visible()
                .await?;
        }
        get_button(page, MOBILE_SESSION_NAME).hover(None).await?;
        page.mouse().down(None).await?;
        tokio::time::sleep(Duration::from_millis(600)).await;
        page.mouse().up(None).await?;
        expect(dialog(page)).to_have_count(0).await?;
        let actions = page.locator(handles::PROJECT_SESSION_ACTIONS.selector());
        expect(actions.clone()).to_be_visible().await?;
        expect(actions.clone()).to_be_focused().await?;
        expect(page.locator(handles::TERM_HOST))
            .to_be_visible()
            .await?;
        actions
            .locator("button[role=\"menuitem\"]")
            .click(None)
            .await?;
        expect_page(page).to_have_url(&server.url("/")).await?;
        errors.assert_silent()
    }
    .await;

    spec.finish(outcome).await
}
