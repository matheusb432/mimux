//! The selector registry: the one place a spec learns how to reach an element.
//!
//! Client-owned UI contracts come from `mimux-ui-contracts`; this module only keeps
//! compatibility aliases and selectors for document or third-party DOM hooks.

pub use mimux_ui_contracts::{element_ids, test_ids, test_ids::*};

// Keep the existing E2E vocabulary while each value remains owned by the shared contract crate.
pub const FILES_OPTIONS_MENU_ID: &str = element_ids::FILES_OPTIONS_MENU;
pub const APPBAR: mimux_ui_contracts::TestId = APP_BAR;
pub const APPBAR_NAV: mimux_ui_contracts::TestId = APP_BAR_NAVIGATION;
pub const APP_TITLE: mimux_ui_contracts::TestId = APP_BAR_TITLE;
pub const TABBAR: mimux_ui_contracts::TestId = APPLICATION_TAB_BAR;
pub const TERMINAL_PICKER_EYEBROW: mimux_ui_contracts::TestId = EYEBROW;
pub const FILES_CRUMB: mimux_ui_contracts::TestId = FILES_BREADCRUMB;
pub const FILES_PRE: mimux_ui_contracts::TestId = FILES_SOURCE_PREVIEW;
pub const TERM_HOST: mimux_ui_contracts::TestId = TERMINAL_HOST;
pub const KEYBAR_KEY: mimux_ui_contracts::TestId = TERMINAL_KEY;

/// The xterm screen layer.
pub const TERMINAL_SCREEN: &str = ".xterm-screen";
/// xterm's hidden input target, which owns terminal focus.
pub const XTERM_HELPER_TEXTAREA: &str = ".xterm-helper-textarea";
/// The xterm row container.
pub const XTERM_ROWS: &str = ".xterm-rows";
/// The Leptos mount point.
pub const APP_ROOT: &str = "#app";
/// The startup splash owned by the document shell.
pub const LAUNCH_SPLASH: &str = "#launch-splash";
/// The document's web-manifest link.
pub const MANIFEST_LINK: &str = "link[rel=\"manifest\"]";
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

/// Builds a selector for a dialog rendered inside `scope`, for asserting that
/// an overlay portalled out of it.
#[must_use]
pub fn dialog_within(scope: impl Into<String>) -> String {
    let scope = scope.into();
    format!(
        "{scope} [role=\"dialog\"]:not([aria-hidden=\"true\"]), {scope} [role=\"alertdialog\"]:not([aria-hidden=\"true\"])"
    )
}
