//! The selector registry: the one place a spec learns how to reach an element.
//!
//! Client-owned UI contracts come from `mimux-ui-contracts`; this module only adds
//! compound selectors for collection members and document or third-party DOM hooks.

pub use mimux_ui_contracts::test_ids::*;

pub const TERM_HOST: &str = r#"[data-testid="terminal-host"][data-terminal-active="true"]"#;

/// The xterm screen layer.
pub const TERMINAL_SCREEN: &str = r#"[data-terminal-active="true"] .xterm-screen"#;
/// xterm's hidden input target, which owns terminal focus.
pub const XTERM_HELPER_TEXTAREA: &str = r#"[data-terminal-active="true"] .xterm-helper-textarea"#;
/// Any active dialog, for counting overlays regardless of accessible name.
pub const ANY_DIALOG: &str = "[role=\"dialog\"]:not([aria-hidden=\"true\"]), [role=\"alertdialog\"]:not([aria-hidden=\"true\"])";
/// A dismissible application toast.
pub const TOAST_BUTTON: &str = "[role=\"status\"] button";

/// Builds a selector for a toast of one level, such as `success` or `error`.
#[must_use]
pub fn toast(level: &str) -> String {
    format!("{TOAST_BUTTON}[data-level=\"{level}\"]")
}

/// Builds a selector for the Files row whose canonical entry name is `name`.
#[must_use]
pub fn file_row(name: &str) -> String {
    test_id_with_attribute(FILES_ROW, "data-file-name", name)
}

/// Builds a selector for the current Files breadcrumb.
#[must_use]
pub fn current_file_breadcrumb() -> String {
    test_id_with_attribute(FILES_BREADCRUMB, "aria-current", "page")
}

/// Builds a selector for the terminal-picker session named `name`.
#[must_use]
pub fn session_button(name: &str) -> String {
    test_id_with_attribute(SESSION_BUTTON, "data-tab-name", name)
}

/// Builds a selector for the terminal quick-switch tab named `name`.
#[must_use]
pub fn terminal_tab(name: &str) -> String {
    test_id_with_attribute(TERMINAL_TAB_ITEM, "data-tab-name", name)
}

/// Builds a selector for the active terminal host rendering `name`.
#[must_use]
pub fn terminal_host(name: &str) -> String {
    test_id_with_attribute(TERMINAL_HOST, "data-terminal-session", name)
}

/// Builds a selector for xterm's input target in one terminal session.
#[must_use]
pub fn xterm_helper_textarea(name: &str) -> String {
    format!("{} .xterm-helper-textarea", terminal_host(name))
}

fn test_id_with_attribute(
    test_id: mimux_ui_contracts::TestId,
    attribute: &str,
    value: &str,
) -> String {
    format!("{}[{attribute}=\"{value}\"]", test_id.selector())
}
