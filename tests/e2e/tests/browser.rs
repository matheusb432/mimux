//! The browser smokes.
//!
//! Every spec is a module of this single test binary. Cargo runs test binaries
//! one at a time, so one binary is what lets specs actually run concurrently;
//! `xtask test-browser` caps the thread count so a run does not open a browser
//! and a server per test at once.
//!
//! The specs live under `browser/`, which keeps them out of Cargo's
//! `tests/*.rs` target discovery. A test target's root resolves modules in its
//! own directory, hence the explicit paths.

#[path = "browser/support.rs"]
mod support;

#[path = "browser/client_path_routes.rs"]
mod client_path_routes;
#[path = "browser/files_html.rs"]
mod files_html;
#[path = "browser/files_profile_scope.rs"]
mod files_profile_scope;
#[path = "browser/files_rolling_compatibility.rs"]
mod files_rolling_compatibility;
#[path = "browser/files_search.rs"]
mod files_search;
#[path = "browser/files_tab.rs"]
mod files_tab;
#[path = "browser/keybar_key_repeat.rs"]
mod keybar_key_repeat;
#[path = "browser/keybar_roundtrip.rs"]
mod keybar_roundtrip;
#[path = "browser/keybar_sticky_modifiers.rs"]
mod keybar_sticky_modifiers;
#[path = "browser/mimux_serve_lifecycle.rs"]
mod mimux_serve_lifecycle;
#[path = "browser/profiles.rs"]
mod profiles;
#[path = "browser/profiles_pwa_freshness.rs"]
mod profiles_pwa_freshness;
#[path = "browser/profiles_settings.rs"]
mod profiles_settings;
#[path = "browser/pwa_static.rs"]
mod pwa_static;
#[path = "browser/shared_tab_headers.rs"]
mod shared_tab_headers;
#[path = "browser/terminal_attach_close.rs"]
mod terminal_attach_close;
#[path = "browser/terminal_copy.rs"]
mod terminal_copy;
#[path = "browser/terminal_new_shell.rs"]
mod terminal_new_shell;
#[path = "browser/terminal_paste.rs"]
mod terminal_paste;
#[path = "browser/terminal_reconnect_on_resume.rs"]
mod terminal_reconnect_on_resume;
#[path = "browser/terminal_settings_layout.rs"]
mod terminal_settings_layout;
#[path = "browser/terminal_switch_stress.rs"]
mod terminal_switch_stress;
#[path = "browser/terminal_to_files.rs"]
mod terminal_to_files;
#[path = "browser/terminal_touch.rs"]
mod terminal_touch;
