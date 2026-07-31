//! Browser end-to-end harness for `mimux-serve`.
//!
//! The specs live in `tests/browser.rs` and drive a real `mimux-serve` process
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

/// The workspace root that contains this harness.
#[must_use]
pub fn repo_root() -> &'static Path {
    static ROOT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    ROOT.get_or_init(|| {
        std::env::current_dir()
            .expect("resolving the current directory failed")
            .ancestors()
            .find(|directory| {
                directory.join("Cargo.toml").is_file() && directory.join("xtask").is_dir()
            })
            .expect("resolving the workspace root failed")
            .to_path_buf()
    })
}

/// The Leptos client crate directory.
#[must_use]
pub fn client_dir() -> PathBuf {
    repo_root().join("crates/frontend/client")
}

/// The Trunk output directory `mimux-serve` embeds at compile time.
#[must_use]
pub fn dist_dir() -> PathBuf {
    client_dir().join("dist")
}
