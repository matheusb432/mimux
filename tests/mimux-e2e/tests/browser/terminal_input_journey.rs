//! Mobile terminal input, clipboard paste, and session closure.

use std::time::Duration;

use anyhow::{Result, anyhow};
use mimux_client::{MimuxClient, request};
use mimux_e2e::{
    app::{self, ProfileFileFilterSeed, ServerOptions, TrackedProjectSeed},
    console, handles, poll, terminal,
};
use mimux_wire::pb::{
    CommandPaletteActionConfiguration, CommandPaletteActionDefinition, CommandPaletteMenu,
    CommandPaletteMenuTarget, CreateCommandPaletteActionRequest, GetActiveProfileRequest,
    ReplaceProfileCommandPaletteRequest, ReplaceProfileKeybarRequest, TerminalActionTarget,
    TerminalBuiltInAction, command_palette_action_definition, command_palette_menu_target,
    terminal_action_target,
};
use playwright_rs::{
    expect,
    protocol::{KeyboardOptions, Page, SelectOption},
};

use crate::support::{
    Spec, TerminalSwipeDirection, dialog, filter_has_text, focus_terminal, get_button,
    get_button_within, get_group, seed_clipboard, swipe_terminal, tap_terminal,
};

const PASTE_COMMAND: &str = "printf 'paste-marker\\n'\n";
const PALETTE_COMMAND: &str = "printf 'palette-action-marker\\n'";
const TYPED_COMMAND: &str = "printf 'typed-marker\\n'";
const MOBILE_SESSION_NAME: &str = "mobile_work";
const ARROW_PROBE: &str = "arrow-position";
const DPAD_HOLD_PROBE: &str = "dpad-repeat";
const HELD_BACKSPACE_PROBE: &str = "repeat-0123456789";

fn scrollback_paste() -> String {
    let mut input = "side-scroll\n".repeat(80);
    input.push_str(PASTE_COMMAND);
    input
}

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
    terminal::expect_buffer_contains(page, ARROW_PROBE).await?;

    focus_guard.focus().await?;
    keyboard_joystick.tap(None).await?;
    expect(focus_guard.clone()).to_be_focused().await?;
    drag_joystick(page, JoystickDrag::DiagonalUpLeft).await?;
    terminal::expect_buffer_contains(page, "arrow-position^[[A").await?;
    expect(focus_guard).to_be_focused().await?;

    focus_terminal(page).await?;
    page.keyboard().press("Control+U", None).await?;
    Ok(())
}

async fn select_directional_control(page: &Page, label: &str) -> Result<()> {
    page.locator(handles::TERMINAL_COMMAND_PALETTE)
        .tap(None)
        .await?;
    get_button(page, "Terminal actions").tap(None).await?;
    get_button(page, "Settings").tap(None).await?;
    page.locator(handles::TERMINAL_SETTINGS_ROW)
        .click(None)
        .await?;

    let selector = page.locator(handles::TERMINAL_DIRECTIONAL_CONTROL);
    expect(selector.clone()).to_be_visible().await?;
    selector
        .select_option(SelectOption::Label(label.to_owned()), None)
        .await?;

    get_button(page, "Settings").click(None).await?;
    get_button(page, "Back").click(None).await?;
    page.locator(handles::session_button(MOBILE_SESSION_NAME))
        .click(None)
        .await?;
    expect(page.locator(handles::TERM_HOST))
        .to_be_visible()
        .await?;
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
    terminal::expect_buffer_contains(page, DPAD_HOLD_PROBE).await?;
    focus_guard.focus().await?;
    get_button_within(&dpad, "Move right").tap(None).await?;
    expect(focus_guard.clone()).to_be_focused().await?;
    hold_dpad_direction_after_pointer_leave(page, "Move up").await?;
    terminal::expect_buffer_contains(page, "dpad-repeat^[[C^[[A^[[A").await?;
    expect(focus_guard).to_be_focused().await?;

    focus_terminal(page).await?;
    page.keyboard().press("Control+U", None).await?;
    Ok(())
}

async fn use_directional_control_setting(page: &Page) -> Result<()> {
    select_directional_control(page, "D-pad").await?;
    use_keyboard_dpad(page).await?;

    select_directional_control(page, "None").await?;
    expect(page.locator(handles::TERMINAL_KEYBOARD_DPAD))
        .to_have_count(0)
        .await?;
    expect(joystick(page, JoystickControl::Keyboard))
        .to_have_count(0)
        .await?;
    expect(joystick(page, JoystickControl::Scroll))
        .to_be_visible()
        .await?;

    select_directional_control(page, "Joystick").await?;
    expect(joystick(page, JoystickControl::Keyboard))
        .to_be_visible()
        .await?;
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
    terminal::expect_buffer_contains(page, "modified-arrow").await?;
    focus_guard.focus().await?;

    control_key.tap(None).await?;
    expect(control_key.clone())
        .to_have_attribute("aria-pressed", "true")
        .await?;
    let marker_count = terminal::snapshot(page)
        .await?
        .lines
        .iter()
        .filter(|line| line.contains("palette-action-marker"))
        .count();
    custom_action.tap(None).await?;
    expect(control_key.clone())
        .to_have_attribute("aria-pressed", "true")
        .await?;
    poll::until(
        "the shared keybar action to send its exact bytes",
        Duration::from_secs(2),
        || async {
            Ok(terminal::snapshot(page)
                .await?
                .lines
                .iter()
                .filter(|line| line.contains("palette-action-marker"))
                .count()
                > marker_count)
        },
    )
    .await?;
    up_key.tap(None).await?;
    let modified_arrow = format!("modified-arrow{PALETTE_COMMAND}^[[1;5A");
    terminal::expect_buffer_contains(page, &modified_arrow).await?;
    expect(control_key.clone())
        .to_have_attribute("aria-pressed", "false")
        .await?;
    expect(focus_guard.clone()).to_be_focused().await?;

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
        .command_palette()
        .create_command_palette_action(request(CreateCommandPaletteActionRequest {
            configuration: Some(CommandPaletteActionConfiguration {
                label: Some(label.to_owned()),
                icon: "terminal".to_owned(),
                color_override: None,
                definition: Some(CommandPaletteActionDefinition {
                    value: Some(command_palette_action_definition::Value::Text(
                        PALETTE_COMMAND.to_owned(),
                    )),
                    submit,
                }),
            }),
        }))
        .await?
        .into_inner()
        .command_palette_action_id)
}

async fn configure_nested_command_palette(server: &app::ServerProcess) -> Result<i64> {
    let client = server.client().await?;
    let profile_id = client
        .profiles()
        .get_active_profile(request(GetActiveProfileRequest {}))
        .await?
        .into_inner()
        .profile
        .ok_or_else(|| anyhow!("active profile response is empty"))?
        .profile_id;
    let palette_action_id = create_text_action(&client, "Palette command", true).await?;
    let keybar_action_id = create_text_action(&client, "Palette text", false).await?;

    client
        .command_palette()
        .replace_profile_command_palette(request(ReplaceProfileCommandPaletteRequest {
            profile_id,
            root_command_palette_menu_id: 1,
            menus: vec![
                CommandPaletteMenu {
                    command_palette_menu_id: 1,
                    label: "Main".to_owned(),
                    icon: "circle-dot".to_owned(),
                    entries: vec![
                        menu_target(command_palette_menu_target::Value::CommandPaletteMenuId(2)),
                        menu_target(command_palette_menu_target::Value::CommandPaletteActionId(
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
                        menu_target(command_palette_menu_target::Value::BuiltInAction(
                            action.into(),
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
    .map(|action| TerminalActionTarget {
        value: Some(terminal_action_target::Value::BuiltInAction(action.into())),
    })
    .collect::<Vec<_>>();
    keybar_actions.push(TerminalActionTarget {
        value: Some(terminal_action_target::Value::CommandPaletteActionId(
            keybar_action_id,
        )),
    });
    client
        .command_palette()
        .replace_profile_keybar(request(ReplaceProfileKeybarRequest {
            profile_id,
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
    terminal::expect_buffer_contains(page, "palette-action-marker").await?;

    seed_clipboard(page, &scrollback_paste()).await?;
    palette_trigger.tap(None).await?;
    expect(palette_trigger.clone()).to_be_focused().await?;
    get_button(page, "Terminal actions").tap(None).await?;
    expect(get_button(page, "Paste clipboard"))
        .to_be_visible()
        .await?;
    expect(palette_trigger.clone())
        .to_have_attribute("aria-label", "Back to previous actions")
        .await?;
    palette_trigger.tap(None).await?;
    get_button(page, "Terminal actions").tap(None).await?;
    get_button(page, "Paste clipboard").tap(None).await?;
    expect(dialog(page)).to_have_count(0).await?;
    terminal::expect_buffer_contains(page, "paste-marker").await?;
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
    let viewport_y_at_bottom = terminal::snapshot(page).await?.viewport_y;
    drag_joystick(page, JoystickDrag::Up).await?;
    poll::until(
        "the side scroll joystick to move xterm toward older content",
        Duration::from_secs(2),
        || async { Ok(terminal::snapshot(page).await?.viewport_y < viewport_y_at_bottom) },
    )
    .await?;
    let viewport_y_after_joystick = terminal::snapshot(page).await?.viewport_y;
    swipe_terminal(page, TerminalSwipeDirection::Up).await?;
    poll::until(
        "an upward terminal swipe to move xterm toward newer content",
        Duration::from_secs(2),
        || async { Ok(terminal::snapshot(page).await?.viewport_y > viewport_y_after_joystick) },
    )
    .await
}

async fn expect_cursor_line_suffix(page: &Page, suffix: &str) -> Result<()> {
    poll::until(
        &format!("the terminal cursor line to end with {suffix:?}"),
        poll::TIMEOUT,
        || async {
            Ok(terminal::snapshot(page)
                .await?
                .cursor_line
                .trim_end()
                .ends_with(suffix))
        },
    )
    .await
}

async fn use_native_backspace(page: &Page) -> Result<()> {
    page.keyboard()
        .type_text(HELD_BACKSPACE_PROBE, None)
        .await?;
    terminal::expect_buffer_contains(page, HELD_BACKSPACE_PROBE).await?;
    terminal::delete_backward_without_key_event(page).await?;
    terminal::delete_backward_without_key_event(page).await?;
    expect_cursor_line_suffix(page, "repeat-01234567").await?;

    page.keyboard()
        .press("Backspace", KeyboardOptions::builder().delay(350.0).build())
        .await?;
    expect_cursor_line_suffix(page, "repeat-0123456").await?;
    page.keyboard().down("Backspace").await?;
    page.keyboard().down("Backspace").await?;
    page.keyboard().up("Backspace").await?;
    poll::advance(Duration::from_millis(250)).await;
    expect_cursor_line_suffix(page, "repeat-01234").await?;

    terminal::delete_backward_with_ime_key_event(page).await?;
    expect_cursor_line_suffix(page, "repeat-0123").await?;
    page.keyboard().press("Control+U", None).await?;
    Ok(())
}

async fn compose_terminal_text(page: &Page) -> Result<()> {
    page.keyboard().type_text("composition-", None).await?;
    expect_cursor_line_suffix(page, "composition-").await?;
    terminal::compose_with_backspace(page, "\u{65e5}").await?;
    expect_cursor_line_suffix(page, "composition-\u{65e5}").await?;
    terminal::compose_with_backspace(page, "").await?;
    page.keyboard().insert_text("X").await?;
    expect_cursor_line_suffix(page, "composition-\u{65e5}X").await?;
    terminal::delete_backward_without_key_event(page).await?;
    expect_cursor_line_suffix(page, "composition-\u{65e5}").await?;
    page.keyboard().insert_text("\u{200b}Z").await?;
    expect_cursor_line_suffix(page, "composition-\u{65e5}\u{200b}Z").await?;
    page.keyboard().press("Control+U", None).await?;
    Ok(())
}

#[tokio::test]
async fn user_edits_terminal_text_with_native_deletion_events() -> Result<()> {
    let Some(spec) = Spec::start("terminal_native_input_journey").await? else {
        return Ok(());
    };
    let outcome = async {
        let workspace = tempfile::tempdir()?;
        let options = ServerOptions::tracked_profile(
            "work",
            vec![TrackedProjectSeed::new(
                workspace.path(),
                "KEY",
                "keyboard",
                MOBILE_SESSION_NAME,
            )],
            ProfileFileFilterSeed::ProfileProjects,
        )?;
        let server = app::start(options).await?;
        let page = &spec.session.page;
        let errors = console::capture_errors(page).await?;
        server.authorize(page).await?;
        page.goto(&server.origin(), None).await?;
        page.locator(handles::session_button(MOBILE_SESSION_NAME))
            .click(None)
            .await?;
        focus_terminal(page).await?;
        use_native_backspace(page).await?;
        compose_terminal_text(page).await?;
        errors.assert_silent()
    }
    .await;
    spec.finish(outcome).await
}

/// A user can open a tmux session, use mobile input controls, paste a command, and close it.
#[tokio::test]
async fn user_operates_and_closes_a_mobile_tmux_session() -> Result<()> {
    let Some(spec) = Spec::start("terminal_input_journey").await? else {
        return Ok(());
    };

    let outcome = async {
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
        let server = app::start(options).await?;
        let shared_action_id = configure_nested_command_palette(&server).await?;
        let page = &spec.session.page;
        let errors = console::capture_errors(page).await?;

        server.authorize(page).await?;

        page.goto(&server.origin(), None).await?;
        expect(filter_has_text(&page.locator(handles::EYEBROW), "Projects"))
            .to_be_visible()
            .await?;

        page.locator(handles::session_button(MOBILE_SESSION_NAME))
            .click(None)
            .await?;
        expect(page.locator(handles::TERM_HOST))
            .to_be_visible()
            .await?;
        assert_eq!(
            terminal::snapshot(page)
                .await?
                .smooth_scroll_duration_milliseconds,
            0
        );
        expect(page.get_by_test_id(&handles::terminal_key("Ctrl")))
            .to_be_visible()
            .await?;

        tap_terminal_and_focus_keyboard(page).await?;

        use_nested_command_palette(page).await?;

        use_keybar_without_restoring_terminal_focus(page, shared_action_id).await?;

        use_keyboard_joystick(page).await?;
        use_directional_control_setting(page).await?;

        page.keyboard().type_text(TYPED_COMMAND, None).await?;
        page.keyboard().press("Enter", None).await?;
        terminal::expect_buffer_contains(page, "typed-marker").await?;

        scroll_terminal_with_joystick_and_swipe(page).await?;

        get_button(page, "Close terminal tab").click(None).await?;
        expect(dialog(page)).to_have_count(0).await?;
        expect(filter_has_text(&page.locator(handles::EYEBROW), "Projects"))
            .to_be_visible()
            .await?;
        errors.assert_silent()
    }
    .await;

    spec.finish(outcome).await
}
