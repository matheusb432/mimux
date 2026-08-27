//! Browser end-to-end harness for `mimux-server`.
//!
//! The specs live in `tests/browser.rs` and drive a real `mimux-server` process
//! through a real browser. This library owns everything they share: the server
//! lifecycle, the browser session, the selector registry, and the bounded waits
//! that stand in for the `wait_for_function` and `to_be_attached` primitives
//! `playwright-rs` 0.15 does not provide.
pub mod app;
pub mod browser;
pub mod console;
pub mod evidence;
pub mod fixtures;
pub mod handles;
pub mod pointer;
pub mod poll;
pub mod terminal;

use std::path::{Path, PathBuf};

/// The workspace root that contains this harness.
#[must_use]
pub fn repo_root() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
}

/// The Leptos client crate directory.
#[must_use]
pub fn client_dir() -> PathBuf {
    repo_root().join("crates/mimux-browser")
}

/// The Trunk output directory `mimux-server` embeds at compile time.
#[must_use]
pub fn dist_dir() -> PathBuf {
    repo_root().join("crates/mimux-server/browser-dist")
}
