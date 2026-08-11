//! The selector registry: the one place a spec learns how to reach an element.
//!
//! Client-owned UI contracts come from `mimux-ui-contracts`; this module only keeps
//! compatibility aliases and selectors for document or third-party DOM hooks.

pub use mimux_ui_contracts::test_ids::*;

pub const APPBAR_NAV: mimux_ui_contracts::TestId = APP_BAR_NAVIGATION;
pub const APP_TITLE: mimux_ui_contracts::TestId = APP_BAR_TITLE;
pub const TERMINAL_PICKER_EYEBROW: mimux_ui_contracts::TestId = EYEBROW;
pub const FILES_PRE: mimux_ui_contracts::TestId = FILES_SOURCE_PREVIEW;
pub const TERM_HOST: &str = r#"[data-testid="terminal-host"][data-terminal-active="true"]"#;
pub const KEYBAR_KEY: mimux_ui_contracts::TestId = TERMINAL_KEY;

/// The xterm screen layer.
pub const TERMINAL_SCREEN: &str = r#"[data-terminal-active="true"] .xterm-screen"#;
/// xterm's hidden input target, which owns terminal focus.
pub const XTERM_HELPER_TEXTAREA: &str = r#"[data-terminal-active="true"] .xterm-helper-textarea"#;
/// Any active dialog, for counting overlays regardless of accessible name.
pub const ANY_DIALOG: &str = "[role=\"dialog\"]:not([aria-hidden=\"true\"]), [role=\"alertdialog\"]:not([aria-hidden=\"true\"])";
/// A dismissible application toast.
pub const TOAST_BUTTON: &str = "[role=\"status\"] button";

/// Builds a selector for the keybar key carrying `label`.
#[must_use]
pub fn keybar_key(label: &str) -> String {
    format!("{}:has-text(\"{label}\")", KEYBAR_KEY.selector())
}

/// Builds a selector for the overview row of the profile named `name`.
#[must_use]
pub fn profile_trigger(name: &str) -> String {
    format!("{}:has-text(\"{name}\")", PROFILE_ROW.selector())
}

/// Builds a selector for the Files row whose canonical entry name is `name`.
#[must_use]
pub fn file_row(name: &str) -> String {
    format!("{}[data-file-name=\"{name}\"]", FILES_ROW.selector())
}

/// Builds a selector for the terminal quick-switch tab named `name`.
#[must_use]
pub fn terminal_tab(name: &str) -> String {
    format!("{}[data-tab-name=\"{name}\"]", TERMINAL_TAB_ITEM.selector())
}
