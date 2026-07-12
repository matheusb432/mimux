//! In-memory port fakes shared by application slice unit tests. The mutable
//! shared-handle fakes are `std::sync::Mutex`-backed (never `tokio::sync`) so
//! `send_now` futures resolve on the first poll.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use domain::{
    repos::Repo,
    tracking::{AgentRecord, AgentsStore},
};
use time::OffsetDateTime;
use wire::TabProfilesConfig;

use crate::ports::{
    AgentsRepo, Clock, FileDirectoryEntry, FileMetadata, FileSystem, FileSystemError,
    FileSystemErrorKind, Mux, RepoSource, TabProfilesRepo, TitleRegistry, TranscriptProbe,
};

/// Shared-handle in-memory [`AgentsRepo`]: clones observe the same store, so a
/// test can hold one handle, move another into a handler, and read back what
/// the handler wrote.
#[derive(Clone, Default)]
pub struct FakeAgentsRepo(Arc<Mutex<AgentsStore>>);

impl AgentsRepo for FakeAgentsRepo {
    fn load(&self) -> AgentsStore {
        self.0.lock().unwrap().clone()
    }

    fn save(&self, store: &AgentsStore) -> anyhow::Result<()> {
        *self.0.lock().unwrap() = store.clone();
        Ok(())
    }

    fn update(&self, mutate: &mut dyn FnMut(&mut AgentsStore)) -> anyhow::Result<AgentsStore> {
        let mut guard = self.0.lock().unwrap();
        mutate(&mut guard);
        Ok(guard.clone())
    }
}

/// Shared-handle in-memory [`TabProfilesRepo`]: clones observe the same config,
/// so one test can both drive a handler and inspect what it persisted.
#[derive(Clone, Default)]
pub struct FakeTabProfilesRepo(Arc<Mutex<TabProfilesConfig>>);

impl FakeTabProfilesRepo {
    #[must_use]
    pub fn seeded(config: TabProfilesConfig) -> Self {
        Self(Arc::new(Mutex::new(config)))
    }
}

impl TabProfilesRepo for FakeTabProfilesRepo {
    fn load(&self) -> TabProfilesConfig {
        self.0.lock().unwrap().clone()
    }

    fn save(&self, config: &TabProfilesConfig) -> anyhow::Result<()> {
        *self.0.lock().unwrap() = config.clone();
        Ok(())
    }

    fn update(
        &self,
        mutate: &mut dyn FnMut(&mut TabProfilesConfig),
    ) -> anyhow::Result<TabProfilesConfig> {
        let mut guard = self.0.lock().unwrap();
        mutate(&mut guard);
        Ok(guard.clone())
    }
}

/// In-memory [`TitleRegistry`]: resolves only the `session_id -> title`
/// mappings it was seeded with; every other lookup misses.
#[derive(Clone, Default)]
pub struct FakeTitleRegistry(HashMap<String, String>);

impl FakeTitleRegistry {
    /// Seed a `session_id -> title` mapping (builder style).
    #[must_use]
    pub fn with(mut self, session_id: &str, title: &str) -> Self {
        self.0.insert(session_id.to_string(), title.to_string());
        self
    }
}

impl TitleRegistry for FakeTitleRegistry {
    fn title_for(&self, session_id: &str) -> Option<String> {
        self.0.get(session_id).cloned()
    }
}

/// A [`Clock`] frozen at a fixed instant.
#[derive(Clone, Copy)]
pub struct FixedClock(pub OffsetDateTime);

impl Clock for FixedClock {
    fn now(&self) -> OffsetDateTime {
        self.0
    }
}

/// In-memory [`Mux`]: returns the live-session list it was seeded with.
#[derive(Clone, Default)]
pub struct FakeMux(Vec<String>);

impl FakeMux {
    /// Seed the mux's live session names (builder style).
    #[must_use]
    pub fn with_live(mut self, live: &[&str]) -> Self {
        self.0 = live.iter().map(|name| (*name).to_string()).collect();
        self
    }
}

impl Mux for FakeMux {
    fn list_sessions(&self) -> Vec<String> {
        self.0.clone()
    }
}

/// In-memory [`RepoSource`]: returns the repo list it was seeded with.
#[derive(Clone, Default)]
pub struct FakeRepoSource(Vec<Repo>);

impl FakeRepoSource {
    /// Seed the fake's repo list (builder style).
    #[must_use]
    pub fn with_repos(mut self, repos: &[Repo]) -> Self {
        self.0 = repos.to_vec();
        self
    }
}

impl RepoSource for FakeRepoSource {
    fn list_repos(&self) -> Vec<Repo> {
        self.0.clone()
    }
}

/// In-memory [`TranscriptProbe`]: a record resolves only when its
/// `transcript_path` is one of the seeded "existing" paths.
#[derive(Clone, Default)]
pub struct FakeTranscriptProbe(HashSet<PathBuf>);

impl FakeTranscriptProbe {
    /// Seed one path the fake should treat as "file exists" (builder style).
    #[must_use]
    pub fn with_existing(mut self, path: impl Into<PathBuf>) -> Self {
        self.0.insert(path.into());
        self
    }
}

impl TranscriptProbe for FakeTranscriptProbe {
    fn probe(&self, record: &AgentRecord) -> Option<PathBuf> {
        let path = record.transcript_path.as_deref().map(PathBuf::from)?;
        self.0.contains(&path).then_some(path)
    }
}

#[derive(Clone, Default)]
pub struct FakeFileSystem {
    home: Option<PathBuf>,
    canonical: HashMap<PathBuf, Result<PathBuf, FileSystemError>>,
    metadata: HashMap<PathBuf, Result<FileMetadata, FileSystemError>>,
    dir_entries: HashMap<PathBuf, Result<Vec<FileDirectoryEntry>, FileSystemError>>,
    files: HashMap<PathBuf, Result<Vec<u8>, FileSystemError>>,
}

impl FakeFileSystem {
    #[must_use]
    pub fn with_home(mut self, path: impl Into<PathBuf>) -> Self {
        self.home = Some(path.into());
        self
    }

    #[must_use]
    pub fn with_canonical(
        mut self,
        requested: impl Into<PathBuf>,
        canonical: impl Into<PathBuf>,
    ) -> Self {
        self.canonical
            .insert(requested.into(), Ok(canonical.into()));
        self
    }

    #[must_use]
    pub fn with_metadata(mut self, path: impl Into<PathBuf>, metadata: FileMetadata) -> Self {
        self.metadata.insert(path.into(), Ok(metadata));
        self
    }

    #[must_use]
    pub fn with_dir_entries(
        mut self,
        path: impl Into<PathBuf>,
        entries: Vec<FileDirectoryEntry>,
    ) -> Self {
        self.dir_entries.insert(path.into(), Ok(entries));
        self
    }

    #[must_use]
    pub fn with_file(mut self, path: impl Into<PathBuf>, bytes: &[u8]) -> Self {
        self.files.insert(path.into(), Ok(bytes.to_vec()));
        self
    }

    fn not_found(path: &Path) -> FileSystemError {
        FileSystemError::new(
            FileSystemErrorKind::NotFound,
            format!("No such file or directory (os error 2): {}", path.display()),
        )
    }
}

impl FileSystem for FakeFileSystem {
    fn home_dir(&self) -> Option<PathBuf> {
        self.home.clone()
    }

    fn canonicalize(&self, path: &Path) -> Result<PathBuf, FileSystemError> {
        self.canonical
            .get(path)
            .cloned()
            .unwrap_or_else(|| Ok(path.to_path_buf()))
    }

    fn metadata(&self, path: &Path) -> Result<FileMetadata, FileSystemError> {
        self.metadata
            .get(path)
            .cloned()
            .unwrap_or_else(|| Err(Self::not_found(path)))
    }

    fn read_dir(&self, path: &Path) -> Result<Vec<FileDirectoryEntry>, FileSystemError> {
        self.dir_entries
            .get(path)
            .cloned()
            .unwrap_or_else(|| Err(Self::not_found(path)))
    }

    fn read(&self, path: &Path) -> Result<Vec<u8>, FileSystemError> {
        self.files
            .get(path)
            .cloned()
            .unwrap_or_else(|| Err(Self::not_found(path)))
    }
}
