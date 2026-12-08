//! Isolated server and browser support for performance benchmarks and the Heron, tool companions,
//! task session, version notice, app update, app launch, home phone, and device lock checks.
pub mod app;
pub mod authentication_answer;
pub mod browser;
pub mod console;
pub mod fixtures;
pub mod handles;
pub mod herdr_project;
pub mod home_phone_relay;
pub mod pointer;
pub mod profile_projects;
pub mod terminal;
pub mod tmux_project;

use std::path::{Path, PathBuf};

/// The workspace root that contains this harness.
#[must_use]
pub fn repo_root() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
}

/// The Trunk output directory `mimux-server` embeds at compile time.
#[must_use]
pub fn dist_dir() -> PathBuf {
    repo_root().join("crates/mimux-server/browser-dist")
}

pub mod stream_network;
