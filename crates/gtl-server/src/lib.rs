//! The git module: gtl's server role, which mimux-server hosts beside its own services.
//!
//! [`GitModule`] owns the module's state in the application database, its project and worktree
//! status watches, and the launch of its diff window; mimux-server serves its routes on its own
//! listener and on gtl's local socket.

mod diff_window;
#[cfg(any(test, feature = "testing"))]
mod harness;
mod module;
mod project_branches;
mod project_statuses;
mod server;
mod services;
mod state;
mod viewer_runtime;
mod worktree_statuses;

pub use diff_window::DiffWindowCommand;
pub use gtl_infra::app_state::legacy_import::LegacyImport;
pub use gtl_local_transport::{LocalEndpoint, LocalListener};
#[cfg(feature = "testing")]
pub use harness::ServerHarness;
pub use module::{GitModule, GitSettings, SERVICE_NAMES};
pub use project_branches::{GitPeers, ProjectBranchUpdates, ProjectBranchWatches};
