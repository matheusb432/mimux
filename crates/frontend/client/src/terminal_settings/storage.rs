use codee::string::FromToStringCodec;
use leptos::prelude::*;
use leptos_use::storage::use_local_storage;

use super::model::{
    ShortcutId, ShortcutMove, TerminalFontSize, TerminalSettings, TerminalSettingsIssue,
    TerminalSettingsLoad, TerminalTheme, load_terminal_settings,
};

/// Local-storage key for the terminal font size.
pub const STORAGE_FONT_SIZE: &str = "sapp.terminal.fontSize";
/// Local-storage key for keybar shortcut order and visibility.
pub const STORAGE_SHORTCUTS: &str = "sapp.terminal.shortcuts";
/// Local-storage key for analog scroll-roller visibility.
pub const STORAGE_SCROLL_ROLLER: &str = "sapp.terminal.scrollRoller";
/// Local-storage key for the terminal color scheme.
pub const STORAGE_TERMINAL_THEME: &str = "sapp.terminal.theme";
/// Reactive terminal preferences and mutation callbacks shared through Leptos context.
#[derive(Clone, Copy)]
pub struct TerminalSettingsCtx {
    pub settings: Signal<TerminalSettings>,
    pub issues: Signal<Vec<TerminalSettingsIssue>>,
    pub set_font_size: Callback<TerminalFontSize>,
    pub step_font_size: Callback<i8>,
    pub toggle_shortcut: Callback<ShortcutId>,
    pub move_shortcut: Callback<(ShortcutId, ShortcutMove)>,
    pub toggle_scroll_roller: Callback<()>,
    pub set_terminal_theme: Callback<TerminalTheme>,
}

/// Loads terminal preferences from local storage and provides their context.
///
/// Invalid values are replaced with their canonical repaired representations.
pub fn provide_terminal_settings() -> TerminalSettingsCtx {
    let (raw_font, set_raw_font, _) =
        use_local_storage::<String, FromToStringCodec>(STORAGE_FONT_SIZE);
    let (raw_shortcuts, set_raw_shortcuts, _) =
        use_local_storage::<String, FromToStringCodec>(STORAGE_SHORTCUTS);
    let (raw_roller, set_raw_roller, _) =
        use_local_storage::<String, FromToStringCodec>(STORAGE_SCROLL_ROLLER);
    let (raw_theme, set_raw_theme, _) =
        use_local_storage::<String, FromToStringCodec>(STORAGE_TERMINAL_THEME);

    let settings = RwSignal::new(TerminalSettings::default());
    let issues = RwSignal::new(Vec::<TerminalSettingsIssue>::new());

    Effect::new(move |_| {
        let load = load_terminal_settings(
            &raw_font.get(),
            &raw_shortcuts.get(),
            &raw_roller.get(),
            &raw_theme.get(),
        );
        let (next, next_issues) = match load {
            TerminalSettingsLoad::Valid(settings) => (settings, Vec::new()),
            TerminalSettingsLoad::Repaired { settings, issues } => {
                set_raw_font.set(settings.font_size().to_storage());
                set_raw_shortcuts.set(settings.shortcuts().to_storage());
                set_raw_roller.set(settings.scroll_roller().to_storage());
                set_raw_theme.set(settings.terminal_theme().to_storage());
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

    let ctx = TerminalSettingsCtx {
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
        toggle_scroll_roller: Callback::new(move |()| {
            let next = settings.get_untracked().scroll_roller().toggled();
            set_raw_roller.set(next.to_storage());
        }),
        set_terminal_theme: Callback::new(move |theme: TerminalTheme| {
            set_raw_theme.set(theme.to_storage());
        }),
    };
    provide_context(ctx);
    ctx
}
