//! Resolve what opening terminal `name` means right now: reattach if the
//! session is live, else a plain shell in the tab's repo (or home).

use std::path::PathBuf;

use domain::terminal::SessionName;

use crate::{
    ports::{FileSystem, RepoSource, ShellClient},
    terminal::open::{TerminalPlan, repo_dir_for, resolve_plan},
};

#[derive(Debug)]
pub struct ResolveTerminalOpen {
    pub name: SessionName,
    pub cwd: Option<PathBuf>,
}

/// Handles [`ResolveTerminalOpen`] over the shell, repo-manifest, and
/// filesystem ports.
#[cqrsy::handler(query, infallible)]
pub fn handle(
    shell: &impl ShellClient,
    repos: &impl RepoSource,
    fs: &impl FileSystem,
    q: ResolveTerminalOpen,
) -> TerminalPlan {
    let live = shell.live_sessions();
    let repo_dir = repo_dir_for(&q.name, &repos.list_repos());
    let home = fs.home_dir().unwrap_or_else(|| PathBuf::from("/"));
    resolve_plan(&q.name, q.cwd, &live, repo_dir, home)
}
