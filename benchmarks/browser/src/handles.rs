//! UI selectors used by browser performance workloads.
//!
//! Client-owned UI contracts come from `mimux-ui-contracts`; this module only adds
//! compound selectors for collection members and document or third-party DOM hooks.

pub use mimux_ui_contracts::test_ids::*;

pub const TERM_HOST: &str = r#"[data-testid="terminal-host"][data-terminal-active="true"]"#;

/// Builds a selector for the Files row whose canonical entry name is `name`.
#[must_use]
pub fn file_row(name: &str) -> String {
    test_id_with_attribute(FILES_ROW, "data-file-name", name)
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
