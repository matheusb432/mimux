//! Stops a gate before it compiles when this checkout lacks what `just setup` prepares, as a fresh
//! worktree does: SQL macros compile against the development database, and server tests serve the
//! client the server embeds. Without either, the gate fails far from the cause.

use std::path::Path;

use anyhow::{Result, bail};

use super::{client, database};

pub(crate) fn exec(root: &Path) -> Result<()> {
    let mut missing = Vec::new();
    if !database::development_database(root).is_file() {
        missing.push("the development database");
    }
    if !client::is_built(root) {
        missing.push("the built client");
    }
    if missing.is_empty() {
        return Ok(());
    }
    bail!(
        "this checkout lacks {}; run `just setup` once in a fresh checkout or worktree",
        missing.join(" and ")
    )
}
