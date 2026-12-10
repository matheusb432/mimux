//! The git module: gtl's server role, which mimux-server hosts beside its own services.
//!
//! [`GitModule`] owns the module's state in the application database, its project and worktree
//! status watches, and the launch of its diff window; mimux-server serves its routes on its
//! loopback listener and on its local socket.

mod box_sync;
mod diff_window;
#[cfg(any(test, feature = "testing"))]
mod harness;
mod module;
mod project_branches;
mod project_membership;
mod project_statuses;
mod server;
mod services;
mod state;
mod viewer_runtime;
mod worktree_statuses;

/// This build's release, which the git module reports to gtl's clients and which their release
/// must match.
pub const RELEASE: &str = env!("CARGO_PKG_VERSION");

pub use diff_window::DiffWindowCommand;
#[cfg(feature = "testing")]
pub use gtl_application::ports::InMemoryProjectCatalogue;
pub use gtl_application::{
    ports::{
        NewCatalogueProject, PeerCheckouts, ProjectCatalogue, ProjectCatalogueAccessError,
        RegisterCatalogueProjectError, SetCatalogueProjectStatusError, SharedPeerCheckouts,
        SharedProjectCatalogue,
    },
    projects::delete_project_settings,
};
pub use gtl_infra::{
    app_state::legacy_import::LegacyImport,
    peer_checkouts::SshPeerCheckouts,
    record_kinds::{GitApplied, GitRecordKind, GitRecordKinds},
};
#[cfg(feature = "testing")]
pub use harness::ServerHarness;
pub use module::{GitModule, GitSettings, SERVICE_NAMES};
pub use project_branches::{GitBoxSync, GitPeers, ProjectBranchUpdates, ProjectBranchWatches};
pub use project_membership::GitProjectMembership;
