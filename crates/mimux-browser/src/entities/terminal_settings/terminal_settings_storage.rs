use codee::string::FromToStringCodec;
use leptos::prelude::*;
use leptos_use::storage::use_local_storage;

use super::terminal_settings_model::{
    ShortcutId, ShortcutMove, TerminalDirectionalControl, TerminalFontSize, TerminalSettings,
    TerminalSettingsIssue, TerminalSettingsLoad, TerminalTheme, load_terminal_settings,
};

/// Local-storage key for the terminal font size.
pub const STORAGE_FONT_SIZE: &str = "mimux.terminal.fontSize";
/// Local-storage key for keybar shortcut order and visibility.
pub const STORAGE_SHORTCUTS: &str = "mimux.terminal.shortcuts";
/// Local-storage key for the terminal color scheme.
pub const STORAGE_TERMINAL_THEME: &str = "mimux.terminal.theme";
/// Local-storage key for the floating terminal directional control.
pub const STORAGE_DIRECTIONAL_CONTROL: &str = "mimux.terminal.directionalControl";
/// Reactive terminal preferences and mutation callbacks shared through Leptos context.
#[derive(Clone, Copy)]
pub struct TerminalSettingsContext {
    pub settings: Signal<TerminalSettings>,
    pub issues: Signal<Vec<TerminalSettingsIssue>>,
    pub set_font_size: Callback<TerminalFontSize>,
    pub step_font_size: Callback<i8>,
    pub toggle_shortcut: Callback<ShortcutId>,
    pub move_shortcut: Callback<(ShortcutId, ShortcutMove)>,
    pub set_terminal_theme: Callback<TerminalTheme>,
    pub set_directional_control: Callback<TerminalDirectionalControl>,
}

/// Loads terminal preferences from local storage and provides their context.
///
/// Invalid values are replaced with their canonical repaired representations.
pub fn provide_terminal_settings() -> TerminalSettingsContext {
    let (raw_font, set_raw_font, _) =
        use_local_storage::<String, FromToStringCodec>(STORAGE_FONT_SIZE);
    let (raw_shortcuts, set_raw_shortcuts, _) =
        use_local_storage::<String, FromToStringCodec>(STORAGE_SHORTCUTS);
    let (raw_theme, set_raw_theme, _) =
        use_local_storage::<String, FromToStringCodec>(STORAGE_TERMINAL_THEME);
    let (raw_directional_control, set_raw_directional_control, _) =
        use_local_storage::<String, FromToStringCodec>(STORAGE_DIRECTIONAL_CONTROL);

    let settings = RwSignal::new(TerminalSettings::default());
    let issues = RwSignal::new(Vec::<TerminalSettingsIssue>::new());

    Effect::new(move |_| {
        let load = load_terminal_settings(
            &raw_font.get(),
            &raw_shortcuts.get(),
            &raw_theme.get(),
            &raw_directional_control.get(),
        );
        let (next, next_issues) = match load {
            TerminalSettingsLoad::Valid(settings) => (settings, Vec::new()),
            TerminalSettingsLoad::Repaired { settings, issues } => {
                set_raw_font.set(settings.font_size().to_storage());
                set_raw_shortcuts.set(settings.shortcuts().to_storage());
                set_raw_theme.set(settings.terminal_theme().to_storage());
                set_raw_directional_control.set(settings.directional_control().to_storage());
                (settings, issues)
            }
        };
        settings.set(next);
        issues.set(next_issues);
    });

    let set_raw_font_for_set = set_raw_font;
    let settings_for_step = settings;
    let set_raw_font_for_step = set_raw_font;
    let settings_for_toggle = settings;
    let set_raw_shortcuts_for_toggle = set_raw_shortcuts;
    let settings_for_move = settings;
    let set_raw_shortcuts_for_move = set_raw_shortcuts;
    let issues_for_move = issues;

    let context = TerminalSettingsContext {
        settings: settings.into(),
        issues: issues.into(),
        set_font_size: Callback::new(move |font_size: TerminalFontSize| {
            set_raw_font_for_set.set(font_size.to_storage());
        }),
        step_font_size: Callback::new(move |delta: i8| {
            let next = settings_for_step.get_untracked().font_size().step(delta);
            set_raw_font_for_step.set(next.to_storage());
        }),
        toggle_shortcut: Callback::new(move |id: ShortcutId| {
            let next = settings_for_toggle.get_untracked().shortcuts().toggle(id);
            set_raw_shortcuts_for_toggle.set(next.to_storage());
        }),
        move_shortcut: Callback::new(move |(id, direction): (ShortcutId, ShortcutMove)| {
            match settings_for_move
                .get_untracked()
                .shortcuts()
                .move_slot(id, direction)
            {
                Ok(next) => set_raw_shortcuts_for_move.set(next.to_storage()),
                Err(issue) => issues_for_move.set(vec![issue]),
            }
        }),
        set_terminal_theme: Callback::new(move |theme: TerminalTheme| {
            set_raw_theme.set(theme.to_storage());
        }),
        set_directional_control: Callback::new(
            move |directional_control: TerminalDirectionalControl| {
                set_raw_directional_control.set(directional_control.to_storage());
            },
        ),
    };
    provide_context(context);
    context
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn storage_keys_use_the_mimux_namespace() {
        assert_eq!(STORAGE_FONT_SIZE, "mimux.terminal.fontSize");
        assert_eq!(
            STORAGE_DIRECTIONAL_CONTROL,
            "mimux.terminal.directionalControl"
        );
        assert_eq!(STORAGE_TERMINAL_THEME, "mimux.terminal.theme");
    }
}
