use leptos::prelude::*;

use super::terminal_settings_model::{
    TerminalFontSize, TerminalSettings, TerminalSettingsIssue, TerminalSettingsLoad, TerminalTheme,
    load_terminal_settings,
};
use crate::shared::browser_storage::{BrowserStorageKey, RawStorageValue};

const TERMINAL_FONT_SIZE_STORAGE_KEY: BrowserStorageKey<RawStorageValue<TerminalFontSize>> =
    BrowserStorageKey::new("mimux.terminal.fontSize");
const TERMINAL_THEME_STORAGE_KEY: BrowserStorageKey<RawStorageValue<TerminalTheme>> =
    BrowserStorageKey::new("mimux.terminal.theme");
/// Reactive terminal preferences and mutation callbacks shared through Leptos context.
#[derive(Clone, Copy)]
pub struct TerminalSettingsContext {
    pub settings: Signal<TerminalSettings>,
    pub issues: Signal<Vec<TerminalSettingsIssue>>,
    pub step_font_size: Callback<i8>,
    pub set_terminal_theme: Callback<TerminalTheme>,
}

/// Loads terminal preferences from local storage and provides their context.
///
/// Invalid values are replaced with their canonical repaired representations.
pub fn provide_terminal_settings() -> TerminalSettingsContext {
    let (raw_font, set_raw_font) = TERMINAL_FONT_SIZE_STORAGE_KEY.use_value();
    let (raw_theme, set_raw_theme) = TERMINAL_THEME_STORAGE_KEY.use_value();

    let settings = RwSignal::new(TerminalSettings::default());
    let issues = RwSignal::new(Vec::<TerminalSettingsIssue>::new());

    Effect::new(move |_| {
        let font = raw_font.get();
        let theme = raw_theme.get();
        let load = load_terminal_settings(font.as_str(), theme.as_str());
        let (next, next_issues) = match load {
            TerminalSettingsLoad::Valid(settings) => (settings, Vec::new()),
            TerminalSettingsLoad::Repaired { settings, issues } => {
                set_raw_font.set(RawStorageValue::new(settings.font_size().to_storage()));
                set_raw_theme.set(RawStorageValue::new(settings.terminal_theme().to_storage()));
                (settings, issues)
            }
        };
        settings.set(next);
        issues.set(next_issues);
    });

    let context = TerminalSettingsContext {
        settings: settings.into(),
        issues: issues.into(),
        step_font_size: Callback::new(move |delta: i8| {
            let next = settings.get_untracked().font_size().step(delta);
            set_raw_font.set(RawStorageValue::new(next.to_storage()));
        }),
        set_terminal_theme: Callback::new(move |theme: TerminalTheme| {
            set_raw_theme.set(RawStorageValue::new(theme.to_storage()));
        }),
    };
    provide_context(context);
    context
}
