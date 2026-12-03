//! Test fixtures for this crate's tests and, through the `testing` feature, downstream test
//! suites. Fixtures panic on setup failure so a test fails at the broken step.
#![allow(
    clippy::unwrap_used,
    clippy::missing_panics_doc,
    clippy::must_use_candidate,
    reason = "test fixtures report setup failures by panicking"
)]

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::Command,
};

use gtl_application::ports::{LfsCopy, PeerCheckouts, PeerProbeError};
#[cfg(test)]
use gtl_models::diffs::{CommitId, PinnedRange};
use gtl_models::{
    git::{RemoteName, RemoteUrl},
    paths::RepositoryRoot,
    projects::branches::CheckoutRefs,
};
use tempfile::TempDir;

use crate::ref_listing;

#[cfg(test)]
pub(crate) fn commit_id(seed: &str) -> CommitId {
    seed.chars()
        .cycle()
        .take(40)
        .collect::<String>()
        .try_into()
        .unwrap()
}

#[cfg(test)]
pub(crate) fn pinned_range(base: &str, head: &str) -> PinnedRange {
    PinnedRange {
        base: commit_id(base),
        head: commit_id(head),
    }
}

/// Creates or extends the database at `database_path` with every migration in the git catalog,
/// in version order, as the application's migrator would.
///
/// Tests do not need durability, so the migration skips the fsyncs that otherwise dominate it.
pub async fn apply_git_catalog(database_path: &Path) {
    let mut connection = <sqlx::SqliteConnection as sqlx::Connection>::connect_with(
        &sqlx::sqlite::SqliteConnectOptions::new()
            .filename(database_path)
            .create_if_missing(true)
            .journal_mode(sqlx::sqlite::SqliteJournalMode::Wal)
            .synchronous(sqlx::sqlite::SqliteSynchronous::Off),
    )
    .await
    .unwrap();
    gtl_application::utils::database::apply_git_catalog(&mut connection).await;
}

/// A real Git repository on `main` for one test.
///
/// It has a commit identity and disabled signing, and its setup commands ignore the user's global
/// and system Git configuration.
#[derive(Debug)]
pub struct TestRepository {
    path: PathBuf,
    /// Keeps a temporary repository directory alive until the fixture drops.
    _directory: Option<TempDir>,
}

impl Default for TestRepository {
    fn default() -> Self {
        Self::new()
    }
}

impl TestRepository {
    /// Initializes an empty repository in a new temporary directory it removes on drop.
    #[must_use]
    pub fn new() -> Self {
        let directory = tempfile::tempdir().unwrap();
        let repository = Self::init(directory.path());
        Self {
            _directory: Some(directory),
            ..repository
        }
    }

    /// Initializes an empty repository at `path`, creating missing directories.
    #[must_use]
    pub fn init(path: impl Into<PathBuf>) -> Self {
        let repository = Self::open(path);
        std::fs::create_dir_all(&repository.path).unwrap();
        repository.git(&["init", "-q", "-b", "main"]);
        for (key, value) in [
            ("user.name", "Test"),
            ("user.email", "test@example.invalid"),
            ("commit.gpgsign", "false"),
            ("tag.gpgsign", "false"),
        ] {
            repository.git(&["config", key, value]);
        }
        repository
    }

    /// Initializes an empty bare repository on `main` at `path`, creating missing directories.
    #[must_use]
    pub fn init_bare(path: impl Into<PathBuf>) -> Self {
        let repository = Self::open(path);
        std::fs::create_dir_all(&repository.path).unwrap();
        repository.git(&["init", "-q", "--bare", "-b", "main"]);
        repository
    }

    /// Wraps an existing repository, linked worktree, or submodule checkout without changing it.
    #[must_use]
    pub fn open(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            _directory: None,
        }
    }

    /// Initializes a bare repository at `path`, adds it as `origin`, and pushes `main` to it with
    /// upstream tracking.
    #[allow(
        clippy::return_self_not_must_use,
        reason = "tests that only push through `origin` discard the handle"
    )]
    pub fn add_bare_origin(&self, path: impl Into<PathBuf>) -> Self {
        let origin = Self::init_bare(path);
        self.git(&["remote", "add", "origin", origin.path.to_str().unwrap()]);
        self.git(&["push", "-q", "-u", "origin", "main"]);
        origin
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    #[must_use]
    pub fn root(&self) -> RepositoryRoot {
        RepositoryRoot::try_new(self.path.clone()).unwrap()
    }

    /// Runs Git in the repository and returns its trimmed standard output.
    pub fn git(&self, arguments: &[&str]) -> String {
        let output = self.git_output(arguments);
        assert!(
            output.status.success(),
            "git {arguments:?} failed in {}: {}",
            self.path.display(),
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap().trim().to_owned()
    }

    fn git_output(&self, arguments: &[&str]) -> std::process::Output {
        Command::new("git")
            .arg("-C")
            .arg(&self.path)
            .args(arguments)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap()
    }

    /// The repository's own branches and tags, absent when Git cannot list them, as for a
    /// directory that only looks like a repository.
    fn refs(&self) -> Option<CheckoutRefs> {
        let output = self.git_output(&[
            "--git-dir",
            &self.path.join(".git").to_string_lossy(),
            "for-each-ref",
            &format!("--format={}", ref_listing::FORMAT),
            ref_listing::HEADS_PREFIX,
            ref_listing::TAGS,
        ]);
        output.status.success().then(|| {
            ref_listing::parse(
                &String::from_utf8(output.stdout).unwrap(),
                ref_listing::HEADS_PREFIX,
            )
            .unwrap()
        })
    }

    /// Writes `contents` to `relative_path`, creating parent directories.
    pub fn write(&self, relative_path: &str, contents: impl AsRef<[u8]>) {
        let path = self.path.join(relative_path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(path, contents).unwrap();
    }

    /// Stages every change and commits it, even when nothing changed, returning the commit ID.
    pub fn commit_all(&self, message: &str) -> String {
        self.git(&["add", "--all"]);
        self.git(&["commit", "-q", "--allow-empty", "-m", message]);
        self.git(&["rev-parse", "HEAD"])
    }
}

/// Peers that keep their checkouts below a local directory each, at the checkouts' absolute
/// paths, so the box sync fetches and fast-forwards real repositories without SSH. A peer without
/// a directory is unreachable, and no peer uses Git LFS.
#[derive(Debug, Clone, Default)]
pub struct LocalPeerCheckouts {
    roots: BTreeMap<RemoteName, PathBuf>,
}

impl LocalPeerCheckouts {
    pub fn new(roots: impl IntoIterator<Item = (RemoteName, PathBuf)>) -> Self {
        Self {
            roots: roots.into_iter().collect(),
        }
    }

    /// Where a peer whose checkouts sit below `root` keeps the checkout at `checkout`.
    pub fn checkout_below(root: &Path, checkout: &Path) -> PathBuf {
        root.join(checkout.strip_prefix("/").unwrap_or(checkout))
    }
}

impl PeerCheckouts for LocalPeerCheckouts {
    fn checkout_url(&self, peer: &RemoteName, checkout: &RepositoryRoot) -> RemoteUrl {
        match self.roots.get(peer) {
            Some(root) => RemoteUrl::try_new(
                Self::checkout_below(root, checkout.as_ref())
                    .to_string_lossy()
                    .into_owned(),
            )
            .unwrap(),
            None => RemoteUrl::on_ssh_host(peer.as_ref(), checkout),
        }
    }

    fn probe(
        &self,
        peer: &RemoteName,
        checkouts: &[RepositoryRoot],
    ) -> Result<BTreeMap<RepositoryRoot, Option<CheckoutRefs>>, PeerProbeError> {
        let root = self
            .roots
            .get(peer)
            .ok_or_else(|| PeerProbeError::Unreachable(format!("{peer} has no directory")))?;
        Ok(checkouts
            .iter()
            .filter_map(|checkout| {
                let copy = Self::checkout_below(root, checkout.as_ref());
                copy.join(".git")
                    .exists()
                    .then(|| (checkout.clone(), TestRepository::open(copy).refs()))
            })
            .collect())
    }

    fn copy_lfs_objects(
        &self,
        _peer: &RemoteName,
        _checkout: &RepositoryRoot,
    ) -> anyhow::Result<LfsCopy> {
        Ok(LfsCopy::NotUsed)
    }
}
