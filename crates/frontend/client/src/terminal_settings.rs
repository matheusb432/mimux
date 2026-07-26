//! Terminal preference model and browser persistence.

mod model;
mod storage;

#[expect(
    unused_imports,
    reason = "keep the existing terminal_settings facade while its implementation is split"
)]
pub use model::{
    ScrollRoller, ShortcutId, ShortcutMove, ShortcutOrder, ShortcutSlot, ShortcutState,
    TerminalFontSize, TerminalSettings, TerminalSettingsIssue, TerminalSettingsLoad,
    TerminalShortcutLoad, TerminalTheme, TerminalThemeTag, load_terminal_settings,
};
#[expect(
    unused_imports,
    reason = "keep existing storage-key paths at the terminal_settings facade"
)]
pub use storage::{
    STORAGE_FONT_SIZE, STORAGE_SCROLL_ROLLER, STORAGE_SHORTCUTS, STORAGE_TERMINAL_THEME,
    TerminalSettingsCtx, provide_terminal_settings,
};
