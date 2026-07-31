//! Terminal preference model and browser persistence.

mod terminal_settings_model;
mod terminal_settings_storage;
mod terminal_theme_palette;

pub(crate) use terminal_settings_model::{
    ShortcutId, ShortcutMove, TerminalFontSize, TerminalTheme,
};
pub(crate) use terminal_settings_storage::{TerminalSettingsContext, provide_terminal_settings};
pub(crate) use terminal_theme_palette::{AnsiPalette, colors_for};
