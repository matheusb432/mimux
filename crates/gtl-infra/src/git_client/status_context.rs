use std::{
    cell::RefCell,
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use super::{metadata_stamp::RepositoryMetadataStamp, status_index_refresh::StatusIndexRefresh};

const OBJECT_CACHE_BYTES: usize = 2 * 1024 * 1024;

#[derive(Clone, Copy)]
struct Budget {
    repositories_max: usize,
    retained_bytes_max: usize,
    object_cache_bytes: usize,
}

impl Budget {
    const SCOPED: Self = Self {
        repositories_max: 15,
        retained_bytes_max: 1024 * 1024,
        object_cache_bytes: 0,
    };
    const RETAINED: Self = Self {
        repositories_max: 64,
        retained_bytes_max: 48 * 1024 * 1024,
        object_cache_bytes: OBJECT_CACHE_BYTES,
    };
}

struct CachedRepository {
    path: PathBuf,
    repository: gix::Repository,
    index_refresh: StatusIndexRefresh,
    retained_bytes: usize,
    configuration: ConfigurationStamp,
}

#[derive(PartialEq, Eq)]
struct ConfigurationStamp(RepositoryMetadataStamp);

impl ConfigurationStamp {
    fn read(repository: &gix::Repository) -> Self {
        Self(RepositoryMetadataStamp::configuration(repository))
    }
}

#[derive(Default)]
struct Contexts {
    repositories: VecDeque<CachedRepository>,
    retained_bytes: usize,
    budget: Option<Budget>,
    cancellation: Option<Arc<AtomicBool>>,
}

impl Contexts {
    fn take(&mut self, path: &Path) -> Option<CachedRepository> {
        let index = self
            .repositories
            .iter()
            .position(|cached| cached.path == path)?;
        let cached = self.repositories.remove(index)?;
        self.retained_bytes -= cached.retained_bytes;
        Some(cached)
    }

    fn retain(&mut self, budget: Budget, cached: CachedRepository) {
        if cached.retained_bytes > budget.retained_bytes_max {
            return;
        }
        while self.retained_bytes.saturating_add(cached.retained_bytes) > budget.retained_bytes_max
            || self.repositories.len() >= budget.repositories_max
        {
            let Some(evicted) = self.repositories.pop_front() else {
                break;
            };
            self.retained_bytes -= evicted.retained_bytes;
        }
        self.retained_bytes += cached.retained_bytes;
        self.repositories.push_back(cached);
    }
}

thread_local! {
    static CONTEXTS: RefCell<Contexts> = RefCell::new(Contexts::default());
}

/// Retains opened repositories on the current thread until dropped.
pub struct StatusContextScope(std::marker::PhantomData<std::rc::Rc<()>>);

impl StatusContextScope {
    pub fn new(cancellation: Arc<AtomicBool>) -> Self {
        Self::start(Budget::SCOPED, Some(cancellation))
    }

    /// Retains more repositories with object caches for a long-lived worker thread.
    pub(super) fn retained() -> Self {
        Self::start(Budget::RETAINED, None)
    }

    fn start(budget: Budget, cancellation: Option<Arc<AtomicBool>>) -> Self {
        CONTEXTS.with_borrow_mut(|contexts| {
            *contexts = Contexts {
                budget: Some(budget),
                cancellation,
                ..Default::default()
            };
        });
        Self(std::marker::PhantomData)
    }

    pub fn invalidate(path: &std::path::Path) {
        let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        CONTEXTS.with_borrow_mut(|contexts| {
            contexts.take(&path);
        });
    }
}

impl Drop for StatusContextScope {
    fn drop(&mut self) {
        CONTEXTS.with_borrow_mut(|contexts| *contexts = Contexts::default());
    }
}

/// Runs `work` with `cancellation` interrupting this thread's status reads.
pub(super) fn with_cancellation<T>(cancellation: Arc<AtomicBool>, work: impl FnOnce() -> T) -> T {
    struct Restore(Option<Arc<AtomicBool>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let previous = self.0.take();
            CONTEXTS.with_borrow_mut(|contexts| contexts.cancellation = previous);
        }
    }
    let _restore =
        Restore(CONTEXTS.with_borrow_mut(|contexts| contexts.cancellation.replace(cancellation)));
    work()
}

pub(crate) fn cancellation() -> Option<Arc<AtomicBool>> {
    CONTEXTS.with_borrow(|contexts| contexts.cancellation.clone())
}

pub(super) fn with_repository<T>(
    path: &std::path::Path,
    read: impl FnOnce(&gix::Repository) -> anyhow::Result<T>,
) -> anyhow::Result<T> {
    with_repository_and_index_refresh(path, |repository, _| read(repository))
}

/// Like [`with_repository`], also lending the stat information earlier status reads refreshed.
pub(super) fn with_repository_and_index_refresh<T>(
    path: &std::path::Path,
    read: impl FnOnce(&gix::Repository, &mut StatusIndexRefresh) -> anyhow::Result<T>,
) -> anyhow::Result<T> {
    let interrupted = cancellation();
    let is_interrupted = || {
        interrupted
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::Relaxed))
    };
    anyhow::ensure!(!is_interrupted(), "status cancelled");
    let (budget, cached) =
        CONTEXTS.with_borrow_mut(|contexts| (contexts.budget, contexts.take(path)));
    let (repository, mut index_refresh) = match cached {
        Some(cached) if cached.configuration == ConfigurationStamp::read(&cached.repository) => {
            (cached.repository, cached.index_refresh)
        }
        Some(_) | None => {
            let mut repository = gix::open(path)?;
            if let Some(budget) = budget.filter(|budget| budget.object_cache_bytes > 0) {
                repository.object_cache_size_if_unset(budget.object_cache_bytes);
            }
            (repository, StatusIndexRefresh::default())
        }
    };
    let configuration = ConfigurationStamp::read(&repository);
    let result = read(&repository, &mut index_refresh);
    anyhow::ensure!(!is_interrupted(), "status cancelled");
    let Some(budget) = budget else {
        return result;
    };
    let Ok(index) = repository.index_or_empty() else {
        return result;
    };
    let retained_bytes = std::mem::size_of_val(index.entries())
        + index.path_backing().len()
        + index_refresh.retained_bytes()
        + budget.object_cache_bytes;
    CONTEXTS.with_borrow_mut(|contexts| {
        contexts.retain(
            budget,
            CachedRepository {
                path: path.to_path_buf(),
                repository,
                index_refresh,
                retained_bytes,
                configuration,
            },
        );
    });
    result
}

#[cfg(test)]
mod tests {
    use gtl_application::ports::{GitClient as _, GitEffect};

    use super::*;
    use crate::testing::TestRepository;

    #[test]
    fn retained_status_reloads_global_and_missing_included_configuration() -> anyhow::Result<()> {
        const CHILD_HOME: &str = "GTL_CONFIG_FRESHNESS_TEST_HOME";
        let Some(home) = std::env::var_os(CHILD_HOME).map(std::path::PathBuf::from) else {
            let home = tempfile::tempdir()?;
            let status = std::process::Command::new(std::env::current_exe()?)
                .args(["--exact", "git_client::status_context::tests::retained_status_reloads_global_and_missing_included_configuration", "--nocapture"])
                .env(CHILD_HOME, home.path())
                .env("HOME", home.path())
                .env("XDG_CONFIG_HOME", home.path().join("xdg"))
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env_remove("GIT_CONFIG_GLOBAL")
                .status()?;
            anyhow::ensure!(status.success(), "isolated configuration regression failed");
            return Ok(());
        };
        let repository = TestRepository::new();
        repository.write("file", "initial");
        repository.commit_all("initial");
        repository.write("extra.cache", "untracked");
        let root = repository.root();
        let _scope = StatusContextScope::retained();
        let files = || -> anyhow::Result<usize> {
            let GitEffect::Applied(tree) = super::super::HybridGitClient.working_tree(&root)?
            else {
                anyhow::bail!("working tree rejected");
            };
            Ok(tree.files.len())
        };
        assert_eq!(files()?, 1);
        let stamp = RepositoryMetadataStamp::read(repository.path(), []);
        std::fs::write(home.join(".gitconfig"), "[include]\npath = included.conf\n")?;
        assert!(!stamp.is_current());
        assert_eq!(files()?, 1);
        let stamp = RepositoryMetadataStamp::read(repository.path(), []);
        std::fs::write(home.join("ignored"), "*.cache\n")?;
        std::fs::write(
            home.join("included.conf"),
            format!(
                "[core]\nexcludesFile = {}\n",
                home.join("ignored").display()
            ),
        )?;
        assert!(!stamp.is_current());
        assert_eq!(files()?, 0);
        let stamp = RepositoryMetadataStamp::read(repository.path(), []);
        std::fs::write(home.join("empty"), "")?;
        std::fs::write(
            home.join("included.conf"),
            format!("[core]\nexcludesFile = {}\n", home.join("empty").display()),
        )?;
        assert!(!stamp.is_current());
        assert_eq!(files()?, 1);
        #[cfg(unix)]
        {
            let external = tempfile::tempdir()?;
            let global = external.path().join("global");
            let included = external.path().join("included");
            let ignored = external.path().join("ignored");
            let global_content = format!(
                "[include]\npath = {}\n",
                home.join("included.conf").display()
            );
            let included_content = format!(
                "[core]\nexcludesFile = {}\n",
                home.join("ignored").display()
            );
            std::fs::write(&global, &global_content)?;
            std::fs::write(&included, &included_content)?;
            std::fs::write(&ignored, "*.cache\n")?;
            for (link, target) in [
                (home.join(".gitconfig"), &global),
                (home.join("included.conf"), &included),
                (home.join("ignored"), &ignored),
            ] {
                std::fs::remove_file(&link)?;
                std::os::unix::fs::symlink(target, link)?;
            }
            assert_eq!(files()?, 0);
            for (target, contents, expected) in [
                (&global, "[core]\n".to_owned(), 1),
                (&global, global_content, 0),
                (
                    &included,
                    format!("[core]\nexcludesFile = {}\n", home.join("empty").display()),
                    1,
                ),
                (&included, included_content, 0),
                (&ignored, String::new(), 1),
            ] {
                let stamp = RepositoryMetadataStamp::read(repository.path(), []);
                std::fs::write(target, contents)?;
                assert!(!stamp.is_current(), "symlink target {}", target.display());
                assert_eq!(files()?, expected);
            }
        }
        Ok(())
    }

    #[test]
    fn cached_status_observes_index_replacement_without_writing_it() -> anyhow::Result<()> {
        let repository = TestRepository::new();
        let root = repository.root();
        let index_path = repository.path().join(".git/index");
        repository.write("file", "initial");
        repository.commit_all("initial");
        let index_before = std::fs::read(&index_path).unwrap();
        let cancellation = Arc::new(AtomicBool::new(false));
        let scope = StatusContextScope::new(cancellation.clone());
        let GitEffect::Applied(first) = super::super::HybridGitClient
            .status_snapshot(&root)
            .unwrap()
        else {
            anyhow::bail!("status rejected")
        };
        repository.write("added", "new");
        repository.git(&["add", "added"]);
        let index_staged = std::fs::read(&index_path).unwrap();
        assert_ne!(index_before, index_staged);
        let GitEffect::Applied(staged) = super::super::HybridGitClient
            .status_snapshot(&root)
            .unwrap()
        else {
            anyhow::bail!("status rejected")
        };
        assert_ne!(first.working_tree, staged.working_tree);
        assert_eq!(std::fs::read(&index_path).unwrap(), index_staged);
        assert_eq!(
            CONTEXTS.with_borrow(|contexts| contexts.repositories.len()),
            1
        );
        cancellation.store(true, Ordering::Relaxed);
        assert!(
            super::super::HybridGitClient
                .status_snapshot(&root)
                .is_err()
        );
        drop(scope);
        assert_eq!(
            CONTEXTS.with_borrow(|contexts| contexts.repositories.len()),
            0
        );
        Ok(())
    }

    #[test]
    fn retained_status_observes_upstream_configuration_changes() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let repository = TestRepository::init(directory.path().join("repository"));
        repository.write("file", "initial");
        repository.commit_all("initial");
        repository.add_bare_origin(directory.path().join("origin.git"));
        repository.git(&["branch", "--unset-upstream"]);
        let root = repository.root();
        let _scope = StatusContextScope::retained();
        let upstream = || -> anyhow::Result<_> {
            match super::super::HybridGitClient.status_snapshot(&root)? {
                GitEffect::Applied(snapshot) => {
                    Ok(snapshot.upstream.map(|upstream| upstream.reference))
                }
                GitEffect::Rejected(detail) => anyhow::bail!(detail),
            }
        };
        assert_eq!(upstream()?, None);
        repository.git(&["branch", "--set-upstream-to", "origin/main"]);
        assert_eq!(
            upstream()?.map(|reference| reference.to_string()),
            Some("origin/main".to_owned())
        );
        let cancellation = Arc::new(AtomicBool::new(true));
        assert!(with_cancellation(cancellation, upstream).is_err());
        assert!(upstream().is_ok());
        Ok(())
    }
}
