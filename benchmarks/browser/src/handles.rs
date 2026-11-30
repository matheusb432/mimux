//! UI selectors used by browser performance workloads.
//!
//! Client-owned UI contracts come from `mimux-ui-contracts`; this module only adds
//! compound selectors for collection members and document or third-party DOM hooks.

pub use mimux_ui_contracts::test_ids::*;

use crate::app::MACHINE_NAME;

pub const TERM_HOST: &str = r#"[data-testid="terminal-host"][data-terminal-active="true"]"#;

/// Builds a selector for the Files row whose canonical entry name is `name`.
#[must_use]
pub fn file_row(name: &str) -> String {
    test_id_with_attribute(FILES_ROW, "data-file-name", name)
}

/// Builds a selector for the quick-switch tab of the session `name` on the server's machine.
#[must_use]
pub fn terminal_tab(name: &str) -> String {
    session_selector(TERMINAL_TAB_ITEM, "data-tab-name", name)
}

/// Builds a selector for the terminal host rendering the session `name` on the server's machine.
#[must_use]
pub fn terminal_host(name: &str) -> String {
    session_selector(TERMINAL_HOST, "data-terminal-session", name)
}

/// Builds a selector for the terminal host of the session `name` while it is the one in view.
#[must_use]
pub fn active_terminal_host(name: &str) -> String {
    format!(r#"{}[data-terminal-active="true"]"#, terminal_host(name))
}

/// Builds a selector for the swipeable workspace content of the session `name`.
#[must_use]
pub fn workspace_swipe_content(name: &str) -> String {
    format!(
        "{} .workspace-swipe-content",
        session_attribute("data-context-name", name)
    )
}

/// Builds a selector for xterm's input target in one terminal session.
#[must_use]
pub fn xterm_helper_textarea(name: &str) -> String {
    format!("{} .xterm-helper-textarea", terminal_host(name))
}

fn session_selector(test_id: mimux_ui_contracts::TestId, attribute: &str, name: &str) -> String {
    format!(
        "{}{}",
        test_id.selector(),
        session_attribute(attribute, name)
    )
}

/// Matches a session of the server's machine, whose name leads the session's once the app learned
/// it.
fn session_attribute(attribute: &str, name: &str) -> String {
    format!(r#":is([{attribute}="{name}"], [{attribute}="{MACHINE_NAME}: {name}"])"#)
}

fn test_id_with_attribute(
    test_id: mimux_ui_contracts::TestId,
    attribute: &str,
    value: &str,
) -> String {
    format!("{}[{attribute}=\"{value}\"]", test_id.selector())
}
