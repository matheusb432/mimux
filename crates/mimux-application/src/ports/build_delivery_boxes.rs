//! This box's checkout and build, and the other boxes `mimux project deliver` installs it on.
//!
//! Boxes keep checkouts at identical paths, so a checkout's root names it on every box.

use std::path::{Path, PathBuf};

use mimux_models::{
    MachineName, RemoteHost,
    build_delivery::{
        ArtifactPath, ArtifactRequirements, BoxPlatform, CommitId, Containment, DeliveryCheckout,
        InstallCommand, Machine,
    },
};
use thiserror::Error;

/// Reads this box's checkout and build.
pub trait DeliverySource {
    /// The checkout containing `directory`; `None` outside a checkout with commits.
    fn observe_checkout(&self, directory: &Path) -> anyhow::Result<Option<DeliveryCheckout>>;

    fn is_file(&self, path: &Path) -> bool;

    /// What the files at `paths` need from a box to run there.
    fn read_requirements(&self, paths: &[PathBuf]) -> anyhow::Result<ArtifactRequirements>;

    fn observe_machine(&self) -> anyhow::Result<Machine>;

    /// Whether the checkout at `root` has `commit` as an ancestor of its `head`.
    fn containment(
        &self,
        root: &Path,
        commit: &CommitId,
        head: &CommitId,
    ) -> anyhow::Result<Containment>;
}

/// Why an operation on another box failed.
#[derive(Debug, Error)]
pub enum DeliveryTargetError {
    /// SSH could not reach the box.
    #[error("cannot reach host `{host}`: {detail}")]
    Unreachable { host: RemoteHost, detail: String },
    #[error(transparent)]
    Failed(#[from] anyhow::Error),
}

/// Why an install on another box did not succeed.
#[derive(Debug, Error)]
pub enum InstallError {
    /// The install never started there, or it ended there.
    #[error(transparent)]
    Ended(#[from] DeliveryTargetError),
    /// This box stopped following the install, which may still be running there.
    #[error(transparent)]
    Abandoned(anyhow::Error),
}

/// Whether the install command finds this box's build in place or compiles the commit itself.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InstallBuild {
    Prebuilt,
    Compile,
}

/// Changes the checkout at the same path on another box.
pub trait DeliveryTargets {
    /// The checkout whose root is `root` on `host`; `None` when `root` is not a checkout root.
    fn observe_checkout(
        &self,
        host: &RemoteHost,
        root: &Path,
    ) -> Result<Option<DeliveryCheckout>, DeliveryTargetError>;

    /// What `host` lacks of what `requirements` names, and its kernel and architecture.
    fn observe_platform(
        &self,
        host: &RemoteHost,
        requirements: &ArtifactRequirements,
    ) -> Result<BoxPlatform, DeliveryTargetError>;

    /// Fetches the `HEAD` of `source_box`'s checkout at `root`, through the SSH alias `host`
    /// gives `source_box`.
    fn fetch(
        &self,
        host: &RemoteHost,
        root: &Path,
        source_box: &MachineName,
    ) -> Result<(), DeliveryTargetError>;

    fn fast_forward(
        &self,
        host: &RemoteHost,
        root: &Path,
        commit: &CommitId,
    ) -> Result<(), DeliveryTargetError>;

    /// Checks `commit` out in a new detached worktree beside `root` and returns its path.
    fn add_worktree(
        &self,
        host: &RemoteHost,
        root: &Path,
        commit: &CommitId,
    ) -> Result<PathBuf, DeliveryTargetError>;

    fn remove_worktree(
        &self,
        host: &RemoteHost,
        root: &Path,
        worktree: &Path,
    ) -> Result<(), DeliveryTargetError>;

    /// Copies `artifacts` from `source_root` to the same relative paths under `directory`.
    fn send_artifacts(
        &self,
        host: &RemoteHost,
        source_root: &Path,
        artifacts: &[ArtifactPath],
        directory: &Path,
    ) -> Result<(), DeliveryTargetError>;

    /// Runs `command` in `directory`, telling it which box delivers and whether the build is in
    /// place; its output streams to this process's own.
    ///
    /// # Errors
    ///
    /// [`InstallError::Abandoned`] when this box stopped waiting for the command or lost its
    /// connection to `host` before the command reported how it ended.
    fn install(
        &self,
        host: &RemoteHost,
        directory: &Path,
        command: &InstallCommand,
        build: InstallBuild,
        source_box: &MachineName,
    ) -> Result<(), InstallError>;

    /// Records `commit` as the build a delivery installed from the checkout at `root`.
    fn record_installed(
        &self,
        host: &RemoteHost,
        root: &Path,
        commit: &CommitId,
    ) -> Result<(), DeliveryTargetError>;
}
