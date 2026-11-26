use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

use ignore::{
    Match,
    gitignore::{Gitignore, GitignoreBuilder},
};
use mimux_application::ports::{
    FileDirectoryEntry, FileMetadata, FileSystem, FileSystemErrorKind, ProjectFileVisibility,
};
use mimux_models::{ProjectFileIgnoreMode, ProjectId};

const PROJECT_CACHE_TTL: Duration = Duration::from_hours(24);
/// How long a directory's ignore rules stand before its `.gitignore` is checked for edits.
const IGNORE_FILE_RECHECK_INTERVAL: Duration = Duration::from_secs(2);
const PROJECTS_CACHED_MAX: usize = 128;
const DIRECTORIES_CACHED_PER_PROJECT_MAX: usize = 1_024;
const DIRECTORY_FINGERPRINTS_CACHED_PER_PROJECT_MAX: usize = 1_024;
/// Bounds the directories read to tell whether a subdirectory holds only ignored files, at what
/// its cached result could hold; a subdirectory the scan cannot finish stays visible.
const DIRECTORIES_SCANNED_MAX: usize = DIRECTORY_FINGERPRINTS_CACHED_PER_PROJECT_MAX;

#[derive(Clone)]
pub struct GitIgnoreFileVisibility<F> {
    file_system: Arc<F>,
    cache: Arc<Mutex<ProjectCaches>>,
    ignore_file_recheck_interval: Duration,
}

impl<F> GitIgnoreFileVisibility<F>
where
    F: FileSystem,
{
    #[must_use]
    pub fn new(file_system: F) -> Self {
        Self::with_ignore_file_recheck_interval(file_system, IGNORE_FILE_RECHECK_INTERVAL)
    }

    fn with_ignore_file_recheck_interval(
        file_system: F,
        ignore_file_recheck_interval: Duration,
    ) -> Self {
        Self {
            file_system: Arc::new(file_system),
            cache: Arc::new(Mutex::new(ProjectCaches::default())),
            ignore_file_recheck_interval,
        }
    }

    fn project_rules(
        &self,
        project_id: &ProjectId,
        configured_root: &Path,
    ) -> Arc<Mutex<ProjectRules>> {
        let now = Instant::now();
        if let Some(rules) = lock(&self.cache).get(project_id, configured_root, now) {
            return rules;
        }

        let loaded = Arc::new(Mutex::new(ProjectRules::load(
            self.file_system.as_ref(),
            configured_root,
            self.ignore_file_recheck_interval,
        )));
        let mut cache = lock(&self.cache);
        if let Some(rules) = cache.get(project_id, configured_root, Instant::now()) {
            return rules;
        }
        cache.insert(
            project_id.clone(),
            configured_root.to_path_buf(),
            Arc::clone(&loaded),
            Instant::now(),
        );
        loaded
    }
}

impl<F> ProjectFileVisibility for GitIgnoreFileVisibility<F>
where
    F: FileSystem,
{
    fn visible_entries(
        &self,
        project_id: &ProjectId,
        configured_root: &Path,
        directory: &Path,
        mode: ProjectFileIgnoreMode,
        entries: Vec<FileDirectoryEntry>,
    ) -> Vec<FileDirectoryEntry> {
        if mode == ProjectFileIgnoreMode::ShowAll {
            lock(&self.cache).remove(project_id);
            return entries;
        }

        let rules = self.project_rules(project_id, configured_root);
        lock(&rules).visible_entries(self.file_system.as_ref(), directory, entries)
    }
}

#[derive(Default)]
struct ProjectCaches {
    entries: HashMap<ProjectId, CachedProject>,
    use_sequence: u64,
}

impl ProjectCaches {
    fn get(
        &mut self,
        project_id: &ProjectId,
        configured_root: &Path,
        now: Instant,
    ) -> Option<Arc<Mutex<ProjectRules>>> {
        let valid = self.entries.get(project_id).is_some_and(|cached| {
            cached.configured_root == configured_root
                && now.saturating_duration_since(cached.loaded_at) < PROJECT_CACHE_TTL
        });
        if !valid {
            self.entries.remove(project_id);
            return None;
        }

        let use_sequence = self.next_use_sequence();
        let cached = self.entries.get_mut(project_id)?;
        cached.last_used = use_sequence;
        Some(Arc::clone(&cached.rules))
    }

    fn insert(
        &mut self,
        project_id: ProjectId,
        configured_root: PathBuf,
        rules: Arc<Mutex<ProjectRules>>,
        loaded_at: Instant,
    ) {
        if self.entries.len() >= PROJECTS_CACHED_MAX {
            self.evict_least_recently_used();
        }
        let last_used = self.next_use_sequence();
        self.entries.insert(
            project_id,
            CachedProject {
                configured_root,
                loaded_at,
                last_used,
                rules,
            },
        );
    }

    fn remove(&mut self, project_id: &ProjectId) {
        self.entries.remove(project_id);
    }

    fn next_use_sequence(&mut self) -> u64 {
        self.use_sequence = self.use_sequence.saturating_add(1);
        self.use_sequence
    }

    fn evict_least_recently_used(&mut self) {
        let oldest = self
            .entries
            .iter()
            .min_by_key(|(_, cached)| cached.last_used)
            .map(|(project_id, _)| project_id.clone());
        if let Some(project_id) = oldest {
            self.entries.remove(&project_id);
        }
    }
}

struct CachedProject {
    configured_root: PathBuf,
    loaded_at: Instant,
    last_used: u64,
    rules: Arc<Mutex<ProjectRules>>,
}

struct ProjectRules {
    project_root: Option<PathBuf>,
    rule_root: Option<PathBuf>,
    directories: HashMap<PathBuf, CachedDirectory>,
    directory_fingerprints_cached: usize,
    use_sequence: u64,
    ignore_file_recheck_interval: Duration,
}

impl ProjectRules {
    fn load(
        file_system: &dyn FileSystem,
        configured_root: &Path,
        ignore_file_recheck_interval: Duration,
    ) -> Self {
        let project_root = file_system
            .open(configured_root)
            .ok()
            .filter(|opened| opened.metadata().is_dir)
            .map(|opened| opened.path().to_path_buf());
        let rule_root = project_root.as_deref().map(|root| {
            containing_git_root(file_system, root).unwrap_or_else(|| root.to_path_buf())
        });
        Self {
            project_root,
            rule_root,
            directories: HashMap::new(),
            directory_fingerprints_cached: 0,
            use_sequence: 0,
            ignore_file_recheck_interval,
        }
    }

    fn visible_entries(
        &mut self,
        file_system: &dyn FileSystem,
        directory: &Path,
        entries: Vec<FileDirectoryEntry>,
    ) -> Vec<FileDirectoryEntry> {
        let (Some(project_root), Some(rule_root)) =
            (self.project_root.clone(), self.rule_root.clone())
        else {
            return entries;
        };
        if !directory.starts_with(&project_root) || !directory.starts_with(&rule_root) {
            return entries;
        }

        let mut matchers = Vec::new();
        for ancestor in directory_chain(&rule_root, directory) {
            if ancestor != rule_root
                && matches_path(&matchers, &ancestor, true).is_some_and(|ignored| ignored)
            {
                return Vec::new();
            }
            if let Some(matcher) = self.matcher_for(file_system, &ancestor) {
                matchers.push(matcher);
            }
        }

        let mut visible = Vec::with_capacity(entries.len());
        for entry in entries {
            if entry.name == ".git" {
                continue;
            }
            let path = directory.join(&entry.name);
            let is_directory = !entry.is_symlink
                && entry
                    .metadata
                    .as_ref()
                    .is_some_and(|metadata| metadata.is_dir);
            if matches_path(&matchers, &path, is_directory).is_some_and(|ignored| ignored) {
                continue;
            }
            if is_directory
                && self.directory_is_effectively_ignored(
                    file_system,
                    &project_root,
                    &path,
                    entry.metadata.as_ref(),
                    &matchers,
                )
            {
                continue;
            }
            visible.push(entry);
        }
        visible
    }

    fn directory_is_effectively_ignored(
        &mut self,
        file_system: &dyn FileSystem,
        project_root: &Path,
        directory: &Path,
        listed_metadata: Option<&FileMetadata>,
        inherited_matchers: &[Arc<Gitignore>],
    ) -> bool {
        if let Some(effectively_ignored) =
            self.directory_visibility_cached(file_system, directory, listed_metadata)
        {
            return effectively_ignored;
        }
        let mut scan_budget = DIRECTORIES_SCANNED_MAX;
        let visibility = self.scan_directory(
            file_system,
            project_root,
            directory,
            inherited_matchers,
            &mut scan_budget,
        );
        let effectively_ignored = matches!(visibility, DirectoryVisibility::EffectivelyIgnored(_));
        self.cache_directory_visibility_result(file_system, directory, visibility);
        effectively_ignored
    }

    fn scan_directory(
        &mut self,
        file_system: &dyn FileSystem,
        project_root: &Path,
        directory: &Path,
        inherited_matchers: &[Arc<Gitignore>],
        scan_budget: &mut usize,
    ) -> DirectoryVisibility {
        let Some(budget_left) = scan_budget.checked_sub(1) else {
            return DirectoryVisibility::Visible(None);
        };
        *scan_budget = budget_left;
        let Ok(opened) = file_system.open(directory) else {
            return DirectoryVisibility::Visible(None);
        };
        if !opened.metadata().is_dir || !opened.path().starts_with(project_root) {
            return DirectoryVisibility::Visible(None);
        }
        let Ok(entries) = opened.read_dir() else {
            return DirectoryVisibility::Visible(None);
        };
        if entries.is_empty() {
            return DirectoryVisibility::Visible(None);
        }

        let mut fingerprints = vec![DirectoryFingerprint {
            path: opened.path().to_path_buf(),
            metadata: opened.metadata().clone(),
        }];
        let directory = opened.path().to_path_buf();
        let mut matchers = inherited_matchers.to_vec();
        if let Some(matcher) = self.matcher_for(file_system, &directory) {
            matchers.push(matcher);
        }
        for entry in entries {
            if entry.name == ".git" {
                continue;
            }
            let path = directory.join(&entry.name);
            let is_directory = !entry.is_symlink
                && entry
                    .metadata
                    .as_ref()
                    .is_some_and(|metadata| metadata.is_dir);
            if matches_path(&matchers, &path, is_directory).is_some_and(|ignored| ignored) {
                continue;
            }
            if !is_directory {
                let witness = (!entry.is_symlink && entry.metadata.is_some())
                    .then(|| VisibleFileWitness { path: path.clone() });
                return DirectoryVisibility::Visible(witness);
            }
            match self.scan_directory(file_system, project_root, &path, &matchers, scan_budget) {
                DirectoryVisibility::Visible(witness) => {
                    return DirectoryVisibility::Visible(witness);
                }
                DirectoryVisibility::EffectivelyIgnored(mut nested_fingerprints) => {
                    fingerprints.append(&mut nested_fingerprints);
                }
            }
        }
        DirectoryVisibility::EffectivelyIgnored(fingerprints)
    }

    fn cache_directory_visibility_result(
        &mut self,
        file_system: &dyn FileSystem,
        directory: &Path,
        visibility: DirectoryVisibility,
    ) {
        let cached = match visibility {
            DirectoryVisibility::Visible(Some(witness)) => {
                CachedDirectoryVisibility::Visible(witness)
            }
            DirectoryVisibility::EffectivelyIgnored(fingerprints) => {
                CachedDirectoryVisibility::EffectivelyIgnored(fingerprints)
            }
            DirectoryVisibility::Visible(None) => return,
        };
        if cached.current(file_system, None) {
            self.cache_directory_visibility(directory, cached);
        }
    }

    fn directory_visibility_cached(
        &mut self,
        file_system: &dyn FileSystem,
        directory: &Path,
        listed_metadata: Option<&FileMetadata>,
    ) -> Option<bool> {
        let use_sequence = self.next_use_sequence();
        let cached = self.directories.get_mut(directory)?;
        cached.last_used = use_sequence;
        let visibility = cached.visibility.as_ref()?;
        if visibility.current(
            file_system,
            listed_metadata.map(|metadata| ListedDirectoryMetadata {
                path: directory,
                metadata,
            }),
        ) {
            return Some(matches!(
                visibility,
                CachedDirectoryVisibility::EffectivelyIgnored(_)
            ));
        }
        let invalidated_fingerprints = cached
            .visibility
            .take()
            .map_or(0, |visibility| visibility.directory_fingerprint_count());
        self.directory_fingerprints_cached = self
            .directory_fingerprints_cached
            .saturating_sub(invalidated_fingerprints);
        None
    }

    fn cache_directory_visibility(
        &mut self,
        directory: &Path,
        visibility: CachedDirectoryVisibility,
    ) {
        if !self.directories.contains_key(directory) {
            return;
        }
        let fingerprint_count = visibility.directory_fingerprint_count();
        if !visibility.cacheable()
            || fingerprint_count > DIRECTORY_FINGERPRINTS_CACHED_PER_PROJECT_MAX
        {
            self.clear_directory_visibility(directory);
            return;
        }
        let previous_fingerprint_count = self
            .directories
            .get(directory)
            .and_then(|cached| cached.visibility.as_ref())
            .map_or(0, CachedDirectoryVisibility::directory_fingerprint_count);
        while self
            .directory_fingerprints_cached
            .saturating_sub(previous_fingerprint_count)
            .saturating_add(fingerprint_count)
            > DIRECTORY_FINGERPRINTS_CACHED_PER_PROJECT_MAX
        {
            if !self.evict_least_recently_used(Some(directory)) {
                return;
            }
        }
        let use_sequence = self.next_use_sequence();
        if let Some(cached) = self.directories.get_mut(directory) {
            cached.last_used = use_sequence;
            cached.visibility = Some(visibility);
            self.directory_fingerprints_cached = self
                .directory_fingerprints_cached
                .saturating_sub(previous_fingerprint_count)
                .saturating_add(fingerprint_count);
        }
    }

    fn clear_directory_visibility(&mut self, directory: &Path) {
        let removed_fingerprints = self
            .directories
            .get_mut(directory)
            .and_then(|cached| cached.visibility.take())
            .map_or(0, |visibility| visibility.directory_fingerprint_count());
        self.directory_fingerprints_cached = self
            .directory_fingerprints_cached
            .saturating_sub(removed_fingerprints);
    }

    fn matcher_for(
        &mut self,
        file_system: &dyn FileSystem,
        directory: &Path,
    ) -> Option<Arc<Gitignore>> {
        let use_sequence = self.next_use_sequence();
        let now = Instant::now();
        if let Some(cached) = self.directories.get_mut(directory) {
            cached.last_used = use_sequence;
            if now.saturating_duration_since(cached.ignore_file.checked_at)
                < self.ignore_file_recheck_interval
            {
                return cached.matcher.clone();
            }
            let stamp = IgnoreFileStamp::read(file_system, directory);
            if stamp == cached.ignore_file.stamp {
                cached.ignore_file.checked_at = now;
                return cached.matcher.clone();
            }
            let matcher = load_ignore_file(file_system, directory);
            cached.matcher.clone_from(&matcher);
            cached.ignore_file = CheckedIgnoreFile {
                stamp,
                checked_at: now,
            };
            // Any cached visibility at or below this directory followed the replaced rules.
            self.forget_directory_visibility();
            return matcher;
        }

        if self.directories.len() >= DIRECTORIES_CACHED_PER_PROJECT_MAX {
            self.evict_least_recently_used(None);
        }
        let stamp = IgnoreFileStamp::read(file_system, directory);
        let matcher = load_ignore_file(file_system, directory);
        self.directories.insert(
            directory.to_path_buf(),
            CachedDirectory {
                matcher: matcher.clone(),
                ignore_file: CheckedIgnoreFile {
                    stamp,
                    checked_at: now,
                },
                last_used: use_sequence,
                visibility: None,
            },
        );
        matcher
    }

    fn forget_directory_visibility(&mut self) {
        for cached in self.directories.values_mut() {
            cached.visibility = None;
        }
        self.directory_fingerprints_cached = 0;
    }

    fn next_use_sequence(&mut self) -> u64 {
        self.use_sequence = self.use_sequence.saturating_add(1);
        self.use_sequence
    }

    fn evict_least_recently_used(&mut self, protected: Option<&Path>) -> bool {
        let oldest = self
            .directories
            .iter()
            .filter(|(directory, _)| protected != Some(directory.as_path()))
            .min_by_key(|(_, cached)| cached.last_used)
            .map(|(directory, _)| directory.clone());
        if let Some(directory) = oldest {
            let removed_fingerprints = self
                .directories
                .remove(&directory)
                .and_then(|cached| cached.visibility)
                .map_or(0, |visibility| visibility.directory_fingerprint_count());
            self.directory_fingerprints_cached = self
                .directory_fingerprints_cached
                .saturating_sub(removed_fingerprints);
            return true;
        }
        false
    }
}

struct CachedDirectory {
    matcher: Option<Arc<Gitignore>>,
    ignore_file: CheckedIgnoreFile,
    last_used: u64,
    visibility: Option<CachedDirectoryVisibility>,
}

/// The `.gitignore` a directory's rules came from, as last seen.
struct CheckedIgnoreFile {
    stamp: IgnoreFileStamp,
    checked_at: Instant,
}

/// A `.gitignore`'s metadata, or why it has none, read before its rules so a later edit
/// changes it.
#[derive(PartialEq, Eq)]
struct IgnoreFileStamp(Result<FileMetadata, FileSystemErrorKind>);

impl IgnoreFileStamp {
    fn read(file_system: &dyn FileSystem, directory: &Path) -> Self {
        Self(
            file_system
                .metadata(&directory.join(".gitignore"))
                .map_err(|error| error.kind),
        )
    }
}

enum DirectoryVisibility {
    Visible(Option<VisibleFileWitness>),
    EffectivelyIgnored(Vec<DirectoryFingerprint>),
}

enum CachedDirectoryVisibility {
    Visible(VisibleFileWitness),
    EffectivelyIgnored(Vec<DirectoryFingerprint>),
}

impl CachedDirectoryVisibility {
    fn directory_fingerprint_count(&self) -> usize {
        match self {
            Self::Visible(_) => 0,
            Self::EffectivelyIgnored(fingerprints) => fingerprints.len(),
        }
    }

    fn cacheable(&self) -> bool {
        match self {
            Self::Visible(_) => true,
            Self::EffectivelyIgnored(fingerprints) => fingerprints
                .iter()
                .all(|fingerprint| fingerprint.metadata.modified.is_some()),
        }
    }

    fn current(
        &self,
        file_system: &dyn FileSystem,
        listed_directory: Option<ListedDirectoryMetadata<'_>>,
    ) -> bool {
        match self {
            Self::Visible(witness) => file_system
                .metadata(&witness.path)
                .is_ok_and(|metadata| !metadata.is_dir),
            Self::EffectivelyIgnored(fingerprints) => fingerprints.iter().all(|fingerprint| {
                if let Some(listed_directory) = listed_directory
                    && fingerprint.path == listed_directory.path
                {
                    return fingerprint.metadata == *listed_directory.metadata;
                }
                file_system.metadata(&fingerprint.path).as_ref() == Ok(&fingerprint.metadata)
            }),
        }
    }
}

#[derive(Clone, Copy)]
struct ListedDirectoryMetadata<'a> {
    path: &'a Path,
    metadata: &'a FileMetadata,
}

struct VisibleFileWitness {
    path: PathBuf,
}

struct DirectoryFingerprint {
    path: PathBuf,
    metadata: FileMetadata,
}

fn containing_git_root(file_system: &dyn FileSystem, project_root: &Path) -> Option<PathBuf> {
    project_root
        .ancestors()
        .find(|directory| file_system.metadata(&directory.join(".git")).is_ok())
        .map(Path::to_path_buf)
}

fn directory_chain(root: &Path, directory: &Path) -> Vec<PathBuf> {
    let mut chain = vec![root.to_path_buf()];
    let Ok(relative) = directory.strip_prefix(root) else {
        return chain;
    };
    let mut current = root.to_path_buf();
    for component in relative.components() {
        current.push(component);
        chain.push(current.clone());
    }
    chain
}

fn load_ignore_file(file_system: &dyn FileSystem, directory: &Path) -> Option<Arc<Gitignore>> {
    let path = directory.join(".gitignore");
    let mut opened = match file_system.open(&path) {
        Ok(opened) => opened,
        Err(error) if error.kind == FileSystemErrorKind::NotFound => return None,
        Err(error) => {
            warn_unusable(&path, &error);
            return None;
        }
    };
    if !opened.metadata().is_file {
        warn_unusable(&path, "path is not a file");
        return None;
    }
    let bytes = match opened.read() {
        Ok(bytes) => bytes,
        Err(error) => {
            warn_unusable(&path, &error);
            return None;
        }
    };
    let text = match String::from_utf8(bytes) {
        Ok(text) => text,
        Err(error) => {
            warn_unusable(&path, &error);
            return None;
        }
    };

    let mut builder = GitignoreBuilder::new(directory);
    for (index, line) in text.lines().enumerate() {
        let line = if index == 0 {
            line.trim_start_matches('\u{feff}')
        } else {
            line
        };
        if let Err(error) = builder.add_line(Some(path.clone()), line) {
            warn_unusable(&path, &error);
            return None;
        }
    }
    match builder.build() {
        Ok(matcher) => Some(Arc::new(matcher)),
        Err(error) => {
            warn_unusable(&path, &error);
            None
        }
    }
}

fn matches_path(matchers: &[Arc<Gitignore>], path: &Path, is_directory: bool) -> Option<bool> {
    matchers
        .iter()
        .rev()
        .find_map(|matcher| match matcher.matched(path, is_directory) {
            Match::Ignore(_) => Some(true),
            Match::Whitelist(_) => Some(false),
            Match::None => None,
        })
}

fn warn_unusable(path: &Path, error: &(impl std::fmt::Display + ?Sized)) {
    tracing::warn!(path = %path.display(), %error, "skipping an unusable ignore file");
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use std::os::unix::fs::symlink;
    use std::{collections::HashMap, process::Command};

    use mimux_application::ports::{FileMetadata, FileSystemError, FileSystemProbe, OpenedPath};

    use super::*;
    use crate::fs::LocalFileSystem;

    #[derive(Clone, Default)]
    struct CountingFileSystem {
        opens: Arc<Mutex<HashMap<PathBuf, usize>>>,
        metadata_reads: Arc<Mutex<HashMap<PathBuf, usize>>>,
    }

    impl CountingFileSystem {
        fn open_count(&self, path: &Path) -> usize {
            *lock(&self.opens).get(path).unwrap_or(&0)
        }

        fn metadata_read_count(&self, path: &Path) -> usize {
            *lock(&self.metadata_reads).get(path).unwrap_or(&0)
        }
    }

    impl FileSystemProbe for CountingFileSystem {
        fn home_dir(&self) -> Option<PathBuf> {
            LocalFileSystem.home_dir()
        }

        fn metadata(&self, path: &Path) -> Result<FileMetadata, FileSystemError> {
            *lock(&self.metadata_reads)
                .entry(path.to_path_buf())
                .or_default() += 1;
            LocalFileSystem.metadata(path)
        }
    }

    impl FileSystem for CountingFileSystem {
        fn open(&self, path: &Path) -> Result<Box<dyn OpenedPath>, FileSystemError> {
            *lock(&self.opens).entry(path.to_path_buf()).or_default() += 1;
            LocalFileSystem.open(path)
        }
    }

    fn project_id() -> ProjectId {
        ProjectId::try_new("MUX".to_owned()).unwrap()
    }

    fn directory_entries(path: &Path) -> Vec<FileDirectoryEntry> {
        LocalFileSystem.open(path).unwrap().read_dir().unwrap()
    }

    fn visible_names<F: FileSystem>(
        visibility: &GitIgnoreFileVisibility<F>,
        project_root: &Path,
        directory: &Path,
    ) -> Vec<String> {
        let mut names = visibility
            .visible_entries(
                &project_id(),
                project_root,
                directory,
                ProjectFileIgnoreMode::GitIgnore,
                directory_entries(directory),
            )
            .into_iter()
            .map(|entry| entry.name)
            .collect::<Vec<_>>();
        names.sort();
        names
    }

    #[test]
    fn root_and_nested_rules_match_git() {
        let repository = tempfile::tempdir().unwrap();
        assert!(
            Command::new("git")
                .args(["init", "--quiet"])
                .current_dir(repository.path())
                .status()
                .unwrap()
                .success()
        );
        let project = repository.path().join("project");
        let nested = project.join("nested");
        std::fs::create_dir_all(&nested).unwrap();
        std::fs::create_dir(project.join("target")).unwrap();
        std::fs::write(
            repository.path().join(".gitignore"),
            "\u{feff}project/target/\n*.log\n",
        )
        .unwrap();
        std::fs::write(nested.join(".gitignore"), "!keep.log\n*.tmp\n").unwrap();
        for path in [
            project.join("debug.log"),
            project.join("main.rs"),
            nested.join("drop.log"),
            nested.join("keep.log"),
            nested.join("scratch.tmp"),
            nested.join("source.rs"),
        ] {
            std::fs::write(path, "fixture\n").unwrap();
        }

        let file_system = CountingFileSystem::default();
        let counts = file_system.clone();
        let visibility = GitIgnoreFileVisibility::new(file_system);

        let root_names = visible_names(&visibility, &project, &project);
        assert_eq!(root_names, ["main.rs", "nested"]);
        assert_eq!(counts.open_count(&nested.join(".gitignore")), 1);

        let nested_names = visible_names(&visibility, &project, &nested);
        assert_eq!(nested_names, [".gitignore", "keep.log", "source.rs"]);
        for entry in directory_entries(&nested) {
            if entry.name == ".gitignore" {
                continue;
            }
            let status = Command::new("git")
                .args(["check-ignore", "--no-index", "--quiet", "--"])
                .arg(nested.join(&entry.name))
                .current_dir(repository.path())
                .status()
                .unwrap();
            let hidden = !nested_names.contains(&entry.name);
            assert_eq!(status.success(), hidden, "Git disagreed for {}", entry.name);
        }
        visible_names(&visibility, &project, &nested);
        assert_eq!(counts.open_count(&repository.path().join(".gitignore")), 1);
        assert_eq!(counts.open_count(&nested.join(".gitignore")), 1);
    }

    #[test]
    fn an_edited_ignore_file_replaces_its_rules_and_what_they_hid() {
        let project = tempfile::tempdir().unwrap();
        let logs = project.path().join("logs");
        std::fs::create_dir(project.path().join(".git")).unwrap();
        std::fs::create_dir(&logs).unwrap();
        std::fs::write(project.path().join(".gitignore"), "*.log\n").unwrap();
        std::fs::write(project.path().join("debug.log"), "log\n").unwrap();
        std::fs::write(project.path().join("notes.txt"), "notes\n").unwrap();
        std::fs::write(logs.join("server.log"), "log\n").unwrap();
        let visibility = GitIgnoreFileVisibility::with_ignore_file_recheck_interval(
            LocalFileSystem,
            Duration::ZERO,
        );
        assert_eq!(
            visible_names(&visibility, project.path(), project.path()),
            [".gitignore", "notes.txt"]
        );

        std::fs::write(project.path().join(".gitignore"), "*.txt\n# edited\n").unwrap();

        assert_eq!(
            visible_names(&visibility, project.path(), project.path()),
            [".gitignore", "debug.log", "logs"]
        );
    }

    #[test]
    fn a_directory_too_large_to_scan_stays_visible() {
        let project = tempfile::tempdir().unwrap();
        let large = project.path().join("large");
        let small = project.path().join("small");
        std::fs::create_dir(project.path().join(".git")).unwrap();
        std::fs::write(project.path().join(".gitignore"), "*.log\n").unwrap();
        for index in 0..DIRECTORIES_SCANNED_MAX {
            let nested = large.join(index.to_string());
            std::fs::create_dir_all(&nested).unwrap();
            std::fs::write(nested.join("entry.log"), "ignored\n").unwrap();
        }
        std::fs::create_dir_all(small.join("nested")).unwrap();
        std::fs::write(small.join("nested").join("entry.log"), "ignored\n").unwrap();
        let visibility = GitIgnoreFileVisibility::new(LocalFileSystem);

        assert_eq!(
            visible_names(&visibility, project.path(), project.path()),
            [".gitignore", "large"]
        );
    }

    #[test]
    fn directory_with_only_ignored_entries_is_hidden() {
        let project = tempfile::tempdir().unwrap();
        let cache = project.path().join("cache");
        let source = project.path().join("source");
        std::fs::create_dir(project.path().join(".git")).unwrap();
        std::fs::create_dir(&cache).unwrap();
        std::fs::create_dir(&source).unwrap();
        std::fs::write(cache.join(".gitignore"), "*\n").unwrap();
        std::fs::write(cache.join("entry.bin"), "ignored\n").unwrap();
        std::fs::write(source.join("main.rs"), "visible\n").unwrap();
        let visibility = GitIgnoreFileVisibility::new(LocalFileSystem);

        let names = visible_names(&visibility, project.path(), project.path());

        assert_eq!(names, ["source"]);
    }

    #[test]
    fn directory_with_entries_ignored_by_an_ancestor_rule_is_hidden() {
        let project = tempfile::tempdir().unwrap();
        let generated = project.path().join("generated");
        std::fs::create_dir(project.path().join(".git")).unwrap();
        std::fs::create_dir(&generated).unwrap();
        std::fs::write(project.path().join(".gitignore"), "generated/*\n").unwrap();
        std::fs::write(generated.join("entry.bin"), "ignored\n").unwrap();
        let visibility = GitIgnoreFileVisibility::new(LocalFileSystem);

        let names = visible_names(&visibility, project.path(), project.path());

        assert_eq!(names, [".gitignore"]);
    }

    #[test]
    fn negated_visible_entry_keeps_its_directory_visible() {
        let project = tempfile::tempdir().unwrap();
        let generated = project.path().join("generated");
        std::fs::create_dir(project.path().join(".git")).unwrap();
        std::fs::create_dir(&generated).unwrap();
        std::fs::write(generated.join(".gitignore"), "*\n!keep.txt\n").unwrap();
        std::fs::write(generated.join("ignored.bin"), "ignored\n").unwrap();
        std::fs::write(generated.join("keep.txt"), "visible\n").unwrap();
        let visibility = GitIgnoreFileVisibility::new(LocalFileSystem);

        let names = visible_names(&visibility, project.path(), project.path());

        assert_eq!(names, ["generated"]);
    }

    #[test]
    fn empty_directory_remains_visible() {
        let project = tempfile::tempdir().unwrap();
        std::fs::create_dir(project.path().join(".git")).unwrap();
        std::fs::create_dir(project.path().join("empty")).unwrap();
        let visibility = GitIgnoreFileVisibility::new(LocalFileSystem);

        let names = visible_names(&visibility, project.path(), project.path());

        assert_eq!(names, ["empty"]);
    }

    #[test]
    fn directory_is_hidden_when_only_its_nested_directory_is_effectively_ignored() {
        let project = tempfile::tempdir().unwrap();
        let leaf = project.path().join("generated").join("leaf");
        std::fs::create_dir(project.path().join(".git")).unwrap();
        std::fs::create_dir_all(&leaf).unwrap();
        std::fs::write(leaf.join(".gitignore"), "*\n").unwrap();
        std::fs::write(leaf.join("entry.bin"), "ignored\n").unwrap();
        let visibility = GitIgnoreFileVisibility::new(LocalFileSystem);

        let names = visible_names(&visibility, project.path(), project.path());

        assert_eq!(names, Vec::<String>::new());
    }

    #[test]
    fn repeated_listing_reuses_an_effectively_ignored_directory_result() {
        let project = tempfile::tempdir().unwrap();
        let cache = project.path().join("cache");
        std::fs::create_dir(project.path().join(".git")).unwrap();
        std::fs::create_dir(&cache).unwrap();
        std::fs::write(cache.join(".gitignore"), "*\n").unwrap();
        std::fs::write(cache.join("entry.bin"), "ignored\n").unwrap();
        let file_system = CountingFileSystem::default();
        let counts = file_system.clone();
        let visibility = GitIgnoreFileVisibility::new(file_system);

        assert_eq!(
            visible_names(&visibility, project.path(), project.path()),
            Vec::<String>::new()
        );
        assert_eq!(
            visible_names(&visibility, project.path(), project.path()),
            Vec::<String>::new()
        );

        assert_eq!(counts.open_count(&cache), 1);
        assert_eq!(counts.open_count(&cache.join(".gitignore")), 1);
    }

    #[test]
    fn cached_ignored_directory_reuses_metadata_from_the_parent_listing() {
        let project = tempfile::tempdir().unwrap();
        let cache = project.path().join("cache");
        std::fs::create_dir(project.path().join(".git")).unwrap();
        std::fs::create_dir(&cache).unwrap();
        std::fs::write(cache.join(".gitignore"), "*\n").unwrap();
        std::fs::write(cache.join("entry.bin"), "ignored\n").unwrap();
        let file_system = CountingFileSystem::default();
        let counts = file_system.clone();
        let visibility = GitIgnoreFileVisibility::new(file_system);

        assert_eq!(
            visible_names(&visibility, project.path(), project.path()),
            Vec::<String>::new()
        );
        let metadata_reads_before = counts.metadata_read_count(&cache);

        assert_eq!(
            visible_names(&visibility, project.path(), project.path()),
            Vec::<String>::new()
        );

        assert_eq!(counts.metadata_read_count(&cache), metadata_reads_before);
    }

    #[test]
    fn repeated_listing_reuses_a_visible_descendant_witness() {
        let project = tempfile::tempdir().unwrap();
        let generated = project.path().join("generated");
        std::fs::create_dir(project.path().join(".git")).unwrap();
        std::fs::create_dir(&generated).unwrap();
        std::fs::write(
            generated.join(".gitignore"),
            "*\n!.gitignore\n!visible.txt\n",
        )
        .unwrap();
        std::fs::write(generated.join("ignored-entry.bin"), "ignored\n").unwrap();
        std::fs::write(generated.join("visible.txt"), "visible\n").unwrap();
        let file_system = CountingFileSystem::default();
        let counts = file_system.clone();
        let visibility = GitIgnoreFileVisibility::new(file_system);

        assert_eq!(
            visible_names(&visibility, project.path(), project.path()),
            ["generated"]
        );
        assert_eq!(
            visible_names(&visibility, project.path(), project.path()),
            ["generated"]
        );

        assert_eq!(counts.open_count(&generated), 1);
    }

    #[test]
    fn cached_visible_directory_is_rechecked_after_its_witness_is_removed() {
        let project = tempfile::tempdir().unwrap();
        let generated = project.path().join("generated");
        let visible = generated.join("visible.txt");
        std::fs::create_dir(project.path().join(".git")).unwrap();
        std::fs::create_dir(&generated).unwrap();
        std::fs::write(generated.join(".gitignore"), ".gitignore\nignored-*\n").unwrap();
        std::fs::write(generated.join("ignored-entry.bin"), "ignored\n").unwrap();
        std::fs::write(&visible, "visible\n").unwrap();
        let visibility = GitIgnoreFileVisibility::new(LocalFileSystem);

        assert_eq!(
            visible_names(&visibility, project.path(), project.path()),
            ["generated"]
        );
        std::fs::remove_file(visible).unwrap();

        assert_eq!(
            visible_names(&visibility, project.path(), project.path()),
            Vec::<String>::new()
        );
    }

    #[test]
    fn cached_ignored_directory_is_rechecked_after_its_entries_change() {
        let project = tempfile::tempdir().unwrap();
        let cache = project.path().join("cache");
        std::fs::create_dir(project.path().join(".git")).unwrap();
        std::fs::create_dir(&cache).unwrap();
        std::fs::write(cache.join(".gitignore"), ".gitignore\nignored-*\n").unwrap();
        std::fs::write(cache.join("ignored-entry.bin"), "ignored\n").unwrap();
        let visibility = GitIgnoreFileVisibility::new(LocalFileSystem);

        assert_eq!(
            visible_names(&visibility, project.path(), project.path()),
            Vec::<String>::new()
        );
        std::fs::write(cache.join("visible.txt"), "visible\n").unwrap();

        assert_eq!(
            visible_names(&visibility, project.path(), project.path()),
            ["cache"]
        );
    }

    #[test]
    fn cached_proxy_ignored_directory_is_rechecked_after_nested_entries_change() {
        let project = tempfile::tempdir().unwrap();
        let generated = project.path().join("generated");
        let leaf = generated.join("leaf");
        std::fs::create_dir(project.path().join(".git")).unwrap();
        std::fs::create_dir_all(&leaf).unwrap();
        std::fs::write(leaf.join(".gitignore"), ".gitignore\nignored-*\n").unwrap();
        std::fs::write(leaf.join("ignored-entry.bin"), "ignored\n").unwrap();
        let visibility = GitIgnoreFileVisibility::new(LocalFileSystem);

        assert_eq!(
            visible_names(&visibility, project.path(), project.path()),
            Vec::<String>::new()
        );
        std::fs::write(leaf.join("visible.txt"), "visible\n").unwrap();

        assert_eq!(
            visible_names(&visibility, project.path(), project.path()),
            ["generated"]
        );
    }

    #[test]
    fn an_unusable_ignore_file_contributes_no_partial_rules() {
        let project = tempfile::tempdir().unwrap();
        std::fs::create_dir(project.path().join(".git")).unwrap();
        std::fs::write(project.path().join("ignored"), "visible\n").unwrap();
        std::fs::write(project.path().join(".gitignore"), b"ignored\n\xff\n").unwrap();
        let file_system = CountingFileSystem::default();
        let counts = file_system.clone();
        let visibility = GitIgnoreFileVisibility::new(file_system);

        assert!(
            visible_names(&visibility, project.path(), project.path())
                .contains(&"ignored".to_owned())
        );
        visible_names(&visibility, project.path(), project.path());
        assert_eq!(counts.open_count(&project.path().join(".gitignore")), 1);
    }

    #[test]
    fn show_all_invalidates_cached_project_rules() {
        let project = tempfile::tempdir().unwrap();
        std::fs::create_dir(project.path().join(".git")).unwrap();
        std::fs::write(project.path().join(".gitignore"), "ignored\n").unwrap();
        std::fs::write(project.path().join("ignored"), "fixture\n").unwrap();
        let file_system = CountingFileSystem::default();
        let counts = file_system.clone();
        let visibility = GitIgnoreFileVisibility::new(file_system);

        visible_names(&visibility, project.path(), project.path());
        visibility.visible_entries(
            &project_id(),
            project.path(),
            project.path(),
            ProjectFileIgnoreMode::ShowAll,
            directory_entries(project.path()),
        );
        visible_names(&visibility, project.path(), project.path());

        assert_eq!(counts.open_count(&project.path().join(".gitignore")), 2);
    }

    #[cfg(unix)]
    #[test]
    fn directory_only_rules_do_not_treat_symlinks_as_directories() {
        let project = tempfile::tempdir().unwrap();
        std::fs::create_dir(project.path().join(".git")).unwrap();
        std::fs::create_dir(project.path().join("target-directory")).unwrap();
        symlink(
            project.path().join("target-directory"),
            project.path().join("linked"),
        )
        .unwrap();
        symlink(
            project.path().join("target-directory"),
            project.path().join("hidden-link"),
        )
        .unwrap();
        std::fs::write(project.path().join(".gitignore"), "linked/\nhidden-link\n").unwrap();
        let visibility = GitIgnoreFileVisibility::new(LocalFileSystem);

        let names = visible_names(&visibility, project.path(), project.path());

        assert!(names.contains(&"linked".to_owned()));
        assert!(!names.contains(&"hidden-link".to_owned()));
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_escape_drops_project_filtering() {
        let project = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::fs::create_dir(project.path().join(".git")).unwrap();
        std::fs::create_dir(outside.path().join(".git")).unwrap();
        std::fs::write(outside.path().join(".gitignore"), "secret\n").unwrap();
        std::fs::write(outside.path().join("secret"), "fixture\n").unwrap();
        symlink(outside.path(), project.path().join("outside")).unwrap();
        let visibility = GitIgnoreFileVisibility::new(LocalFileSystem);

        let names = visible_names(
            &visibility,
            project.path(),
            &outside.path().canonicalize().unwrap(),
        );

        assert!(names.contains(&".git".to_owned()));
        assert!(names.contains(&"secret".to_owned()));
    }
}
