//! Git checkouts that session worktrees are planned beside.

use std::{
    future::Future,
    path::{Path, PathBuf},
};

/// Frontends create the planned worktree and run its setup on their own host, so the server only
/// locates the checkout.
pub trait ProjectWorktreeClient: Clone + Send + Sync + 'static {
    type Error: std::error::Error + Send + Sync + 'static;

    /// Finds the top-level directory of the Git checkout containing `directory`, within a bound.
    fn checkout_root(
        &self,
        directory: &Path,
    ) -> impl Future<Output = Result<PathBuf, Self::Error>> + Send;
}
