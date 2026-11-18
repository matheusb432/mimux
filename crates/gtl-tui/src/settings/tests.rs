use gtl_models::tui_keybindings::TuiKeybindings;
use gtl_wire::viewer::{
    FieldUpdate, ResetSettings, ViewerSettingsRecovery, ViewerTheme, ViewerUserSettings,
};
use ratatui::{
    crossterm::event::{KeyCode, KeyEvent, KeyModifiers},
    layout::Rect,
};

use super::{Item, Settings, SettingsCommand, UserSettingsState, draw, fields::Field};
use crate::{
    motion::Direction,
    tests::{rows, user_settings},
    theme::ThemeStyles,
};

fn valid() -> UserSettingsState {
    UserSettingsState::Valid(Box::new(user_settings()))
}

fn invalid() -> UserSettingsState {
    UserSettingsState::Invalid(ViewerSettingsRecovery {
        configuration_path: "/fixture/config/git-tools/config.toml".into(),
        diagnostic: Some("`theme` is not a known theme".into()),
        revision: "fixture-revision".into(),
    })
}

fn press(screen: &mut Settings, state: &UserSettingsState, code: KeyCode) -> SettingsCommand {
    screen.key(
        KeyEvent::new(code, KeyModifiers::NONE),
        &TuiKeybindings::default(),
        state,
        "",
    )
}

fn screen_text(
    screen: &mut Settings,
    state: &UserSettingsState,
    width: u16,
    height: u16,
) -> String {
    let keybindings = TuiKeybindings::default();
    screen.prepare_frame(Rect::new(0, 0, width, height), &keybindings, state);
    let theme = ThemeStyles::new(ViewerTheme::Dark, true);
    rows(width, height, |frame| {
        draw(frame, screen, state, &theme, &keybindings, "");
    })
    .join("\n")
}

#[test]
fn edits_flip_the_shown_value_and_carry_the_loaded_revision() {
    let settings = user_settings();
    let theme = Field::Theme.edit(&settings, Direction::Forward);
    assert_eq!(theme.theme, FieldUpdate::Update(ViewerTheme::Dark));
    assert_eq!(theme.expected_revision, Some(settings.revision));
    assert_eq!(
        Field::Theme.edit(&settings, Direction::Backward).theme,
        FieldUpdate::Update(ViewerTheme::Carbon)
    );
    let dark = ViewerUserSettings {
        configured_theme: Some(ViewerTheme::Dark),
        ..user_settings()
    };
    assert_eq!(
        Field::Theme.edit(&dark, Direction::Backward).theme,
        FieldUpdate::Clear
    );
    assert_eq!(
        Field::TerminalNoConfirmation
            .edit(&settings, Direction::Forward)
            .tui_push_confirmation_required,
        FieldUpdate::Update(false),
        "checking the opt-out turns confirmation off"
    );
    assert_eq!(
        Field::TerminalWrapLines
            .edit(&settings, Direction::Forward)
            .tui_wrap_lines,
        FieldUpdate::Update(!settings.tui_preferences.wrap_lines)
    );
}

#[test]
fn every_section_renders_its_values_and_keys_stay_read_only() {
    let state = valid();
    let mut screen = Settings::default();
    assert_eq!(screen.items[screen.selected], Item::Field(Field::Theme));
    press(&mut screen, &state, KeyCode::Up);
    assert_eq!(screen.items[screen.selected], Item::Field(Field::Theme));
    let text = screen_text(&mut screen, &state, 100, 40);
    for expected in [
        "APPEARANCE",
        "Theme",
        "‹ Built-in default (Dark) ›",
        "[x] Focus window when opening a diff",
        "TERMINAL",
        "Sort files by",
        "Colors for the desktop viewer, saved diffs, and this terminal.",
    ] {
        assert!(text.contains(expected), "{expected}\n{text}");
    }
    let key = screen
        .items
        .iter()
        .position(|item| matches!(item, Item::TerminalKey(_)))
        .unwrap();
    screen.selected = key;
    assert!(matches!(
        press(&mut screen, &state, KeyCode::Enter),
        SettingsCommand::None
    ));
    assert!(screen.status.contains("read-only"), "{}", screen.status);
    let text = screen_text(&mut screen, &state, 45, 20);
    assert!(text.contains("move_up"), "{text}");
    assert!(text.contains("k, Up"), "{text}");
}

#[test]
fn a_change_waits_for_the_previous_save_and_a_stale_save_reloads() {
    let state = valid();
    let mut screen = Settings::default();
    assert!(matches!(
        press(&mut screen, &state, KeyCode::Enter),
        SettingsCommand::Save(_)
    ));
    assert!(matches!(
        press(&mut screen, &state, KeyCode::Enter),
        SettingsCommand::None
    ));
    screen.saved(
        Err(
            gtl_client::ViewerClientError::Failed(gtl_models::failure::Failure::Settings(
                gtl_models::failure::SettingsFailure::Stale,
            ))
            .into(),
        ),
        ToString::to_string,
    );
    assert!(screen.take_reload());
    assert!(
        screen.status.contains("changed elsewhere"),
        "{}",
        screen.status
    );
    assert!(matches!(
        press(&mut screen, &state, KeyCode::Enter),
        SettingsCommand::Save(_)
    ));
}

#[test]
fn invalid_settings_offer_editing_retrying_and_a_confirmed_reset() {
    let state = invalid();
    let mut screen = Settings::default();
    let text = screen_text(&mut screen, &state, 100, 24);
    assert!(text.contains("Settings are invalid"), "{text}");
    assert!(text.contains("`theme` is not a known theme"), "{text}");
    assert!(text.contains("X Back up config.toml"), "{text}");
    assert!(matches!(
        press(&mut screen, &state, KeyCode::Char('e')),
        SettingsCommand::EditFile(path) if path.ends_with("config.toml")
    ));
    assert!(matches!(
        press(&mut screen, &state, KeyCode::Char('r')),
        SettingsCommand::None
    ));
    assert!(screen.take_reload());
    assert!(matches!(
        press(&mut screen, &state, KeyCode::Char('X')),
        SettingsCommand::None
    ));
    let dialog = screen_text(&mut screen, &state, 100, 24);
    assert!(
        dialog.contains("Replace the invalid settings with defaults?"),
        "{dialog}"
    );
    assert!(matches!(
        press(&mut screen, &state, KeyCode::Enter),
        SettingsCommand::Reset(ResetSettings { revision }) if revision == "fixture-revision"
    ));
    assert!(matches!(
        press(&mut screen, &valid(), KeyCode::Char('X')),
        SettingsCommand::None
    ));
    assert!(
        screen.status.contains("only replaces an invalid"),
        "{}",
        screen.status
    );
}
