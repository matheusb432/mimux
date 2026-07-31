//! The selector registry: the one place a spec learns how to reach an element.
//!
//! Component classes are style-free marker classes rather than Tailwind
//! `@utility` names, so they match as plain class selectors. A few elements
//! carry a small additive marker class purely for this registry because their
//! styling is inline utilities. The xterm DOM, `#app`, and `link[rel]` entries
//! target external or document-level hooks.

/// `button.sess-row` -- a row in the session picker.
pub const SESSION_BUTTON: &str = "button.sess-row";
/// The top application bar.
pub const APPBAR: &str = ".shell-bar";
/// The navigation cluster inside the application bar.
pub const APPBAR_NAV: &str = ".shell-bar .shell-nav";
/// The title inside the application bar.
pub const APP_TITLE: &str = ".shell-bar .shell-title";
/// The bottom application tab bar.
pub const TABBAR: &str = ".tabbar";
/// The Terminal row inside the settings screen.
pub const TERMINAL_SETTINGS_ROW: &str =
    ".settings-tgroup button.settings-trow:has-text(\"Terminal\")";
/// The Terminal entry in the application tab bar.
pub const TERMINAL_TAB_BUTTON: &str = ".tabbar button:has-text(\"Terminal\")";
/// The Files entry in the application tab bar.
pub const FILES_TAB_BUTTON: &str = ".tabbar button:has-text(\"Files\")";
/// A row in the Files listing.
pub const FILES_ROW: &str = "button.fsrow";
/// A breadcrumb segment above the Files listing.
pub const FILES_CRUMB: &str = "button.fscrumb";
/// The Files search input.
pub const FILES_SEARCH_INPUT: &str = "input.fssearch";
/// The visible title in the Files toolbar.
pub const FILES_TITLE: &str = ".files-title";
/// The control that closes Files search.
pub const FILES_SEARCH_CLOSE: &str = "button.fssearch-close";
/// The file-preview block.
pub const FILES_PRE: &str = "pre.fspre";
/// The sandboxed rendered-HTML preview frame.
pub const FILES_HTML_FRAME: &str = "iframe.fshtml";
/// The control that selects rendered HTML preview.
pub const FILES_RENDERED_MODE: &str = "button.fshtml-rendered";
/// The control that selects HTML source preview.
pub const FILES_SOURCE_MODE: &str = "button.fshtml-source";
/// The eyebrow label above the terminal picker.
pub const TERMINAL_PICKER_EYEBROW: &str = ".eyebrow";
/// A single key in the keyboard accessory bar.
pub const KEYBAR_KEY: &str = "nav.keybar .key";
/// The element hosting the xterm viewport.
pub const TERM_HOST: &str = ".termhost";
/// The control that opens terminal actions.
pub const TERMINAL_ACTIONS: &str = "button[aria-label=\"Terminal actions\"]";
/// The control that enters terminal text-selection mode.
pub const TERMINAL_SELECT: &str = "button.term-select";
/// The control that copies the current terminal selection.
pub const TERMINAL_COPY_SELECTION: &str = "button.term-copy-selection";
/// The control that cancels terminal text-selection mode.
pub const TERMINAL_CANCEL_SELECTION: &str = "button.term-cancel-selection";
/// The xterm screen layer.
pub const TERMINAL_SCREEN: &str = ".xterm-screen";
/// The terminal quick-switch tab strip.
pub const TERMINAL_TABS: &str = ".termtabs";
/// A single terminal quick-switch tab.
pub const TERMINAL_TAB_ITEM: &str = "[data-terminal-tab]";
/// The keyboard accessory bar.
pub const KEYBAR: &str = "nav.keybar";
/// xterm's hidden input target, which owns terminal focus.
pub const XTERM_HELPER_TEXTAREA: &str = ".xterm-helper-textarea";
/// The xterm row container.
pub const XTERM_ROWS: &str = ".xterm-rows";
/// The Leptos mount point.
pub const APP_ROOT: &str = "#app";
pub const LAUNCH_SPLASH: &str = "#launch-splash";
/// The document's web-manifest link.
pub const MANIFEST_LINK: &str = "link[rel=\"manifest\"]";
/// Any dialog, for counting overlays regardless of accessible name.
pub const ANY_DIALOG: &str = "[role=\"dialog\"]";
/// A dismissible application toast.
pub const TOAST_BUTTON: &str = "[role=\"status\"] button";
/// The scroll roller's draggable knob.
pub const SCROLL_ROLLER_KNOB: &str = ".knob";

/// Builds a selector for the keybar key carrying `label`.
#[must_use]
pub fn keybar_key(label: &str) -> String {
    format!("{KEYBAR_KEY}:has-text(\"{label}\")")
}

/// Builds a selector for the overview row of the profile named `name`.
#[must_use]
pub fn profile_trigger(name: &str) -> String {
    format!("button[id^=\"profile-trigger-\"]:has-text(\"{name}\")")
}

/// Builds a selector for the Files row whose canonical entry name is `name`.
#[must_use]
pub fn file_row(name: &str) -> String {
    format!("{FILES_ROW}[data-file-name=\"{name}\"]")
}

/// Builds a selector for the terminal quick-switch tab named `name`.
#[must_use]
pub fn terminal_tab(name: &str) -> String {
    format!("{TERMINAL_TAB_ITEM}[data-tab-name=\"{name}\"]")
}

/// Builds a selector for a dialog rendered inside `scope`, for asserting that
/// an overlay portalled out of it.
#[must_use]
pub fn dialog_within(scope: &str) -> String {
    format!("{scope} [role=\"dialog\"]")
}
