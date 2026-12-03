//! The other boxes' checkouts, which keep the same absolute paths as this box's.

use std::{collections::BTreeMap, sync::Arc};

use gtl_models::{
    git::{RemoteName, RemoteUrl},
    paths::RepositoryRoot,
    projects::branches::CheckoutRefs,
};

/// Reaches the checkouts of the other boxes, each named by the remote named after it.
pub trait PeerCheckouts: Send + Sync {
    /// The URL the remote named after `peer` fetches the checkout at `checkout` from.
    fn checkout_url(&self, peer: &RemoteName, checkout: &RepositoryRoot) -> RemoteUrl;

    /// Which of `checkouts` hold a Git checkout at the same path on `peer`, asked at once, each
    /// with the branch tips and tag names the peer's copy holds, absent when the peer could not
    /// list them.
    ///
    /// # Errors
    ///
    /// Returns [`PeerProbeError::Unreachable`] when `peer` cannot be reached, and
    /// [`PeerProbeError::Failed`] when it answered something else.
    fn probe(
        &self,
        peer: &RemoteName,
        checkouts: &[RepositoryRoot],
    ) -> Result<BTreeMap<RepositoryRoot, Option<CheckoutRefs>>, PeerProbeError>;

    /// Copies the Git LFS objects `peer`'s copy of `checkout` holds that this box's repository
    /// lacks, which a fetch does not carry, when this box's repository uses Git LFS.
    ///
    /// # Errors
    ///
    /// Returns an error when the copy fails or cannot finish in time.
    fn copy_lfs_objects(
        &self,
        peer: &RemoteName,
        checkout: &RepositoryRoot,
    ) -> anyhow::Result<LfsCopy>;
}

/// The peer-checkouts adapter a process root composes.
pub type SharedPeerCheckouts = Arc<dyn PeerCheckouts>;

/// Why a probe of a peer's checkouts said nothing about them.
#[derive(Debug, thiserror::Error)]
pub enum PeerProbeError {
    /// The peer could not be reached, as while it is off; the detail is the transport's message.
    #[error("unreachable: {0}")]
    Unreachable(String),
    #[error("probing the peer's checkouts failed")]
    Failed(#[source] anyhow::Error),
}

/// What copying a peer's Git LFS objects did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LfsCopy {
    /// This box's repository does not use Git LFS, so nothing was copied.
    NotUsed,
    Copied,
}
