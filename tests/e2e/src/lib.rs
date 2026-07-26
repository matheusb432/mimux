//! Browser end-to-end harness for `sapp-serve`.
//!
//! The specs live in `tests/browser.rs` and drive a real `sapp-serve` process
//! through a real browser. This library owns everything they share: the server
//! lifecycle, the browser session, the selector registry, and the bounded waits
//! that stand in for the `wait_for_function` and `to_be_attached` primitives
//! `playwright-rs` 0.15 does not provide.
#![allow(
    clippy::missing_panics_doc,
    reason = "capture buffers unwrap their own mutexes; a poisoned lock means a spec thread \
              already panicked, and the harness has nothing better to report"
)]

pub mod app;
pub mod browser;
pub mod console;
pub mod evidence;
pub mod fixtures;
pub mod handles;
pub mod pointer;
pub mod poll;
pub mod touch;
pub mod ws;

use std::path::{Path, PathBuf};

/// The workspace root, derived from this crate's manifest directory
/// (`<root>/tests/e2e`).
#[must_use]
pub fn repo_root() -> &'static Path {
    static ROOT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    ROOT.get_or_init(|| {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(2)
            .expect("crate manifest sits two levels below the workspace root")
            .to_path_buf()
    })
}

/// The Leptos client crate directory.
#[must_use]
pub fn client_dir() -> PathBuf {
    repo_root().join("crates/frontend/client")
}

/// The Trunk output directory `sapp-serve` embeds at compile time.
#[must_use]
pub fn dist_dir() -> PathBuf {
    client_dir().join("dist")
}
