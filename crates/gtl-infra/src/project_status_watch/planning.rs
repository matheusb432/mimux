use std::{
    collections::BTreeSet,
    io::ErrorKind,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

use anyhow::Context as _;
use gix::bstr::ByteSlice as _;

use super::PLAN_BYTES_MAX;
use crate::git_client::metadata_stamp::RepositoryMetadataStamp;
const WATCHES_PER_PROJECT_MAX: usize = 2048;
const PLAN_ENTRIES_MAX: usize = 100_000;
const IGNORED_AND_FILES_MAX: usize = 8192;

/// What one planning step needs a live watch to report while the plan is still being built.
pub(super) enum WatchCoverage<'a> {
    /// Everything under the directory, because the rules that narrow it are not known yet.
    Tree(&'a Path),
    /// Only this path, which needs a watch on its parent to be seen at all.
    Entry { parent: &'a Path, path: &'a Path },
}

impl WatchCoverage<'_> {
    pub(super) const fn directory(&self) -> &Path {
        match self {
            Self::Tree(directory) => directory,
            Self::Entry { parent, .. } => parent,
        }
    }
}

#[derive(Default)]
pub(super) struct Plan {
    pub(super) directories: BTreeSet<PathBuf>,
    worktrees: Vec<PathBuf>,
    ignored: BTreeSet<PathBuf>,
    metadata: BTreeSet<PathBuf>,
    files: BTreeSet<PathBuf>,
    pub(super) indexes: BTreeSet<PathBuf>,
    pub(super) index_stamps: Vec<RepositoryMetadataStamp>,
    bytes: usize,
    provisional_trees: BTreeSet<PathBuf>,
    provisional_entries: BTreeSet<PathBuf>,
}

impl Plan {
    pub(super) fn bytes(&self) -> usize {
        self.bytes
    }

    pub(super) fn accepts(&self, path: &Path) -> bool {
        // Each rejected sibling runs this under the plan lock that setup also needs for every
        // directory, so its cost must not grow with the size of the worktree.
        if self.provisional_entries.contains(path)
            || contains_ancestor_of(&self.provisional_trees, path)
        {
            return true;
        }
        if self.files.contains(path) {
            return true;
        }
        if contains_ancestor_of(&self.metadata, path) {
            return path.extension().is_none_or(|extension| extension != "lock");
        }
        self.worktrees.iter().any(|root| path.starts_with(root))
            && !contains_ancestor_of(&self.ignored, path)
    }

    pub(super) fn status_metadata(&self, path: &Path) -> bool {
        self.files.contains(path)
            && path.file_name().is_some_and(|name| {
                matches!(
                    name.to_str(),
                    Some("HEAD" | "index" | "packed-refs" | "shallow")
                )
            })
            || contains_ancestor_of(&self.metadata, path)
                && !self.directories.contains(path)
                && !path.is_dir()
    }

    pub(super) fn replans(&self, path: &Path) -> bool {
        path.file_name().is_some_and(|name| {
            matches!(
                name.to_str(),
                Some(
                    ".git"
                        | "commondir"
                        | "gitdir"
                        | "config"
                        | "config.worktree"
                        | ".gitconfig"
                        | "exclude"
                        | "ignore"
                        | ".gitignore"
                        | ".gitattributes"
                        | ".gitmodules"
                )
            )
        }) || self.files.contains(path)
            && !path.file_name().is_some_and(|name| {
                matches!(
                    name.to_str(),
                    Some("HEAD" | "index" | "packed-refs" | "shallow")
                )
            })
    }

    pub(super) fn cover_provisionally(&mut self, coverage: &WatchCoverage<'_>) {
        self.directories.insert(coverage.directory().to_path_buf());
        match coverage {
            WatchCoverage::Tree(directory) => {
                self.provisional_trees.insert(directory.to_path_buf());
            }
            WatchCoverage::Entry { path, .. } => {
                self.provisional_entries.insert(path.to_path_buf());
            }
        }
    }

    fn account(&mut self, path: &Path) -> anyhow::Result<()> {
        self.bytes += path.as_os_str().len() + 96;
        anyhow::ensure!(self.bytes <= PLAN_BYTES_MAX, "watch setup budget exceeded");
        Ok(())
    }

    /// Registers even a directory already watched, so a file's parent can widen to a tree.
    fn watch(
        &mut self,
        coverage: &WatchCoverage<'_>,
        register: &mut impl FnMut(&WatchCoverage<'_>) -> anyhow::Result<()>,
    ) -> anyhow::Result<()> {
        let directory = coverage.directory();
        if !self.directories.contains(directory) {
            anyhow::ensure!(
                self.directories.len() < WATCHES_PER_PROJECT_MAX,
                "project watch budget exceeded"
            );
            self.account(directory)?;
        }
        register(coverage)?;
        self.directories.insert(directory.to_path_buf());
        Ok(())
    }

    fn directory(
        &mut self,
        path: &Path,
        register: &mut impl FnMut(&WatchCoverage<'_>) -> anyhow::Result<()>,
    ) -> anyhow::Result<()> {
        self.watch(&WatchCoverage::Tree(path), register)
    }

    fn insert_file(&mut self, path: PathBuf) -> anyhow::Result<()> {
        if !self.files.contains(&path) {
            anyhow::ensure!(
                self.files.len() < 128,
                "metadata file watch budget exceeded"
            );
            self.account(&path)?;
            self.files.insert(path);
        }
        Ok(())
    }

    fn file(
        &mut self,
        path: PathBuf,
        register: &mut impl FnMut(&WatchCoverage<'_>) -> anyhow::Result<()>,
    ) -> anyhow::Result<()> {
        if let Some(parent) = path.parent()
            && parent.is_dir()
        {
            self.watch(
                &WatchCoverage::Entry {
                    parent,
                    path: &path,
                },
                register,
            )?;
        }
        self.insert_file(path)
    }
}

fn contains_ancestor_of(paths: &BTreeSet<PathBuf>, path: &Path) -> bool {
    path.ancestors().any(|ancestor| paths.contains(ancestor))
}

#[cfg(test)]
pub(super) fn plan(path: &Path, cancellation: &AtomicBool) -> anyhow::Result<Plan> {
    plan_with_registration(path, cancellation, &mut |_| Ok(()))
}

pub(super) fn plan_with_registration(
    path: &Path,
    cancellation: &AtomicBool,
    register: &mut impl FnMut(&WatchCoverage<'_>) -> anyhow::Result<()>,
) -> anyhow::Result<Plan> {
    let path = match dunce::canonicalize(path) {
        Ok(path) => path,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            let parent =
                dunce::canonicalize(path.parent().context("missing watch root has no parent")?)?;
            parent.join(path.file_name().context("missing watch root has no name")?)
        }
        Err(error) => return Err(error.into()),
    };
    let mut plan = Plan::default();
    let mut visited = 0;
    if path.join(".git").exists() {
        collect_repository(
            &gix::open(&path)?,
            &mut plan,
            cancellation,
            &mut visited,
            0,
            register,
        )?;
    } else {
        plan.file(path.clone(), register)?;
        if path.is_dir() {
            plan.directory(&path, register)?;
            plan.insert_file(path.join(".git"))?;
        }
    }
    Ok(plan)
}

fn collect_repository(
    repository: &gix::Repository,
    plan: &mut Plan,
    cancellation: &AtomicBool,
    visited: &mut usize,
    depth: usize,
    register: &mut impl FnMut(&WatchCoverage<'_>) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    anyhow::ensure!(depth <= 8, "submodule watch depth exceeded");
    let root = repository
        .workdir()
        .ok_or_else(|| anyhow::anyhow!("repository has no worktree"))?;
    plan.account(root)?;
    plan.worktrees.push(root.to_path_buf());
    plan.file(root.to_path_buf(), register)?;
    plan.file(root.join(".git"), register)?;
    plan.index_stamps.push(RepositoryMetadataStamp::from_paths([
        repository.index_path()
    ]));
    collect_worktree(repository, plan, cancellation, visited, register)?;
    collect_metadata(repository, plan, cancellation, visited, register)?;
    if let Some(submodules) = repository.submodules()? {
        for submodule in submodules {
            if let Some(repository) = submodule.open()? {
                collect_repository(
                    &repository,
                    plan,
                    cancellation,
                    visited,
                    depth + 1,
                    register,
                )?;
            }
        }
    }
    Ok(())
}

fn collect_worktree(
    repository: &gix::Repository,
    plan: &mut Plan,
    cancellation: &AtomicBool,
    visited: &mut usize,
    register: &mut impl FnMut(&WatchCoverage<'_>) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    let root = repository
        .workdir()
        .ok_or_else(|| anyhow::anyhow!("repository has no worktree"))?;
    let index = repository.index_or_empty()?;
    let mut excludes = repository.excludes(
        &index,
        None,
        gix::worktree::stack::state::ignore::Source::WorktreeThenIdMappingIfNotSkipped,
    )?;
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        anyhow::ensure!(
            !cancellation.load(Ordering::Relaxed),
            "watch setup cancelled"
        );
        plan.directory(&directory, register)?;
        for entry in std::fs::read_dir(&directory)? {
            *visited += 1;
            anyhow::ensure!(
                !cancellation.load(Ordering::Relaxed) && plan.bytes() <= PLAN_BYTES_MAX,
                "watch setup budget exceeded"
            );
            anyhow::ensure!(
                plan.ignored.len() + plan.files.len() < IGNORED_AND_FILES_MAX,
                "watch filter budget exceeded"
            );
            anyhow::ensure!(
                *visited <= PLAN_ENTRIES_MAX,
                "watch traversal budget exceeded"
            );
            let entry = entry?;
            let path = entry.path();
            if entry.file_name() == ".git" {
                plan.account(&path)?;
                plan.ignored.insert(path);
                continue;
            }
            let relative = path.strip_prefix(root)?;
            let relative_bytes =
                gix::path::to_unix_separators_on_windows(gix::path::into_bstr(relative)?);
            let tracked_directory = index.path_is_directory(relative_bytes.as_bstr());
            let directory = entry.file_type()?.is_dir();
            let tracked =
                tracked_directory || index.entry_by_path(relative_bytes.as_bstr()).is_some();
            let ignored = !tracked
                && excludes
                    .at_path(relative, directory.then_some(gix::index::entry::Mode::DIR))?
                    .is_excluded();
            if ignored {
                plan.account(&path)?;
                plan.ignored.insert(path);
                continue;
            }
            if directory && !path.join(".git").exists() {
                pending.push(path);
                anyhow::ensure!(
                    pending.len() + plan.directories.len() <= WATCHES_PER_PROJECT_MAX,
                    "watch traversal budget exceeded"
                );
            }
        }
    }
    Ok(())
}

fn collect_metadata(
    repository: &gix::Repository,
    plan: &mut Plan,
    cancellation: &AtomicBool,
    visited: &mut usize,
    register: &mut impl FnMut(&WatchCoverage<'_>) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    for metadata in [repository.git_dir(), repository.common_dir()] {
        let metadata = dunce::canonicalize(metadata)?;
        plan.directory(&metadata, register)?;
        for name in [
            "HEAD",
            "index",
            "config",
            "config.worktree",
            "packed-refs",
            "shallow",
            "commondir",
            "gitdir",
        ] {
            plan.file(metadata.join(name), register)?;
        }
        plan.file(metadata.join("info/exclude"), register)?;
        let refs = metadata.join("refs");
        if plan.metadata.insert(refs.clone()) {
            plan.account(&refs)?;
        }
        collect_refs(refs, plan, cancellation, visited, register)?;
    }
    let index_path = repository.index_path();
    if plan.indexes.insert(index_path.clone()) {
        plan.account(&index_path)?;
    }
    plan.file(index_path, register)?;
    let config = repository.config_snapshot();
    for section in config.plumbing().sections() {
        if let Some(path) = &section.meta().path {
            plan.file(path.clone(), register)?;
        }
    }
    if let Some(path) = config.trusted_path("core.excludesFile")? {
        plan.file(path, register)?;
    }
    if let Some(base) = directories::BaseDirs::new() {
        plan.file(base.config_dir().join("git/ignore"), register)?;
        plan.file(base.home_dir().join(".gitconfig"), register)?;
    }
    Ok(())
}

pub(super) fn index_coverage_missing(plan: &Plan) -> anyhow::Result<bool> {
    let mut visited = 0;
    for root in &plan.worktrees {
        let repository = gix::open(root)?;
        let index = repository.index_or_empty()?;
        for entry in index.entries() {
            visited += 1;
            anyhow::ensure!(
                visited <= PLAN_ENTRIES_MAX,
                "index watch coverage budget exceeded"
            );
            let relative = gix::path::from_bstr(entry.path(&index))?;
            let path = root.join(&*relative);
            if !plan.accepts(&path) {
                return Ok(true);
            }
            let directory = if entry.mode == gix::index::entry::Mode::COMMIT {
                path.as_path()
            } else {
                path.parent().context("tracked path has no parent")?
            };
            if parent_coverage_missing(plan, root, directory) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn parent_coverage_missing(plan: &Plan, root: &Path, directory: &Path) -> bool {
    for directory in directory
        .ancestors()
        .take_while(|directory| directory.starts_with(root))
    {
        if plan.directories.contains(directory) {
            break;
        }
        if directory.is_dir() {
            return true;
        }
    }
    false
}

fn collect_refs(
    refs: PathBuf,
    plan: &mut Plan,
    cancellation: &AtomicBool,
    visited: &mut usize,
    register: &mut impl FnMut(&WatchCoverage<'_>) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    let mut refs_pending = vec![refs];
    while let Some(directory) = refs_pending.pop() {
        if !directory.is_dir() {
            continue;
        }
        plan.directory(&directory, register)?;
        for entry in std::fs::read_dir(directory)? {
            *visited += 1;
            anyhow::ensure!(
                *visited <= PLAN_ENTRIES_MAX && !cancellation.load(Ordering::Relaxed),
                "metadata watch traversal stopped"
            );
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                refs_pending.push(entry.path());
            }
        }
    }
    Ok(())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::testing::TestRepository;

    #[test]
    fn registration_precedes_enumeration_and_accounts_each_retained_path() {
        let repository = TestRepository::new();
        let root = repository.path().canonicalize().unwrap();
        let created = root.join("created-at-registration");
        let mut registrations = BTreeSet::new();
        let plan = plan_with_registration(&root, &AtomicBool::new(false), &mut |coverage| {
            let directory = coverage.directory();
            registrations.insert(directory.to_path_buf());
            if directory == root.as_path() && !created.exists() {
                std::fs::create_dir(&created)?;
                std::fs::write(created.join("file"), "during setup")?;
            }
            Ok(())
        })
        .unwrap();
        assert!(plan.directories.contains(&created));
        assert_eq!(plan.directories, registrations);
        let bytes = plan
            .directories
            .iter()
            .chain(&plan.ignored)
            .chain(&plan.metadata)
            .chain(&plan.files)
            .chain(&plan.worktrees)
            .chain(&plan.indexes)
            .map(|path| path.as_os_str().len() + 96)
            .sum::<usize>();
        assert_eq!(plan.bytes(), bytes);
    }

    #[test]
    fn status_metadata_does_not_replan_but_config_and_ref_directories_do() {
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary.path();
        let index = root.join("index");
        let config = root.join("config");
        let refs = root.join("refs");
        std::fs::create_dir(&refs).unwrap();
        let plan = Plan {
            files: BTreeSet::from([index.clone(), config.clone()]),
            metadata: BTreeSet::from([refs.clone()]),
            directories: BTreeSet::from([refs.clone()]),
            ..Plan::default()
        };
        assert!(!plan.replans(&index));
        assert!(plan.status_metadata(&index));
        assert!(plan.replans(&config));
        assert!(!plan.status_metadata(&config));
        assert!(!plan.replans(&refs.join("main")));
        assert!(plan.status_metadata(&refs.join("main")));
        assert!(!plan.status_metadata(&refs));
        let branch_directory = refs.join("heads");
        std::fs::create_dir(&branch_directory).unwrap();
        assert!(!plan.status_metadata(&branch_directory));
    }

    #[test]
    fn ignored_entries_reject_their_descendants_but_not_siblings_sharing_a_name_prefix() {
        let root = Path::new("/r");
        let plan = Plan {
            worktrees: vec![root.to_path_buf()],
            ignored: BTreeSet::from([
                root.join("target"),
                root.join("debug.log"),
                root.join("sub/.git"),
            ]),
            metadata: BTreeSet::from([root.join(".git/refs")]),
            ..Plan::default()
        };
        for rejected in [
            "target",
            "target/a/b",
            "debug.log",
            "sub/.git/x",
            ".git/refs/heads/main.lock",
        ] {
            assert!(!plan.accepts(&root.join(rejected)), "{rejected}");
        }
        for accepted in [
            "target2/x",
            "debug.log.bak",
            "src/x",
            ".git/refs/heads/main",
        ] {
            assert!(plan.accepts(&root.join(accepted)), "{accepted}");
        }
    }

    #[test]
    fn symlinked_roots_accept_canonical_events_for_present_and_missing_repositories() {
        let temporary = tempfile::tempdir().unwrap();
        let actual = temporary.path().join("actual");
        std::fs::create_dir(&actual).unwrap();
        let alias = temporary.path().join("alias");
        std::os::unix::fs::symlink(&actual, &alias).unwrap();
        let actual = actual.canonicalize().unwrap();

        let existing = plan(&alias, &AtomicBool::new(false)).unwrap();
        assert!(existing.accepts(&actual.join(".git")));
        assert!(existing.directories.contains(&actual));

        let missing = plan(&alias.join("new-project"), &AtomicBool::new(false)).unwrap();
        assert!(missing.accepts(&actual.join("new-project")));
        assert!(missing.directories.contains(&actual));
    }

    #[test]
    fn linked_worktrees_accept_canonical_events_for_aliased_git_metadata() {
        let temporary = tempfile::tempdir().unwrap();
        let repository =
            TestRepository::init(temporary.path().canonicalize().unwrap().join("actual"));
        let actual = repository.path();
        let alias = temporary.path().join("alias");
        std::os::unix::fs::symlink(actual, &alias).unwrap();
        let linked = temporary.path().join("linked");
        repository.commit_all("initial");
        repository.git(&[
            "worktree",
            "add",
            "-qb",
            "feature",
            linked.to_str().unwrap(),
        ]);
        std::fs::write(
            linked.join(".git"),
            format!("gitdir: {}/.git/worktrees/linked\n", alias.display()),
        )
        .unwrap();

        let watch = plan(&linked, &AtomicBool::new(false)).unwrap();
        assert!(watch.accepts(&actual.join(".git/worktrees/linked/index")));
        assert!(watch.accepts(&actual.join(".git/refs/heads/another")));
    }
}
