//! Ports: the external capabilities feature slices call, one trait per
//! capability. Concrete adapters live in `infra`; in-memory fakes for slice
//! unit tests live in `crate::testing`.

use std::{
    path::{Path, PathBuf},
    time::SystemTime,
};

use domain::{
    repos::Repo,
    tracking::{AgentRecord, AgentsStore},
};
use time::OffsetDateTime;
use wire::TabProfilesConfig;

use crate::terminal::open::TerminalPlan;

/// Persistence for the hook-fed tracked-agents store.
///
/// `Send + Sync` so handlers holding one satisfy `cqrsy::Handler`'s bounds;
/// every adapter (file-backed, in-memory fake) is trivially both.
pub trait AgentsRepo: Send + Sync {
    /// The stored value, or the empty default when missing/corrupt — a broken
    /// store must never crash the hook or the server.
    fn load(&self) -> AgentsStore;

    /// Persist `store` atomically (readers never observe a torn write).
    ///
    /// # Errors
    ///
    /// Returns an error on any persistence failure.
    fn save(&self, store: &AgentsStore) -> anyhow::Result<()>;

    /// Read-modify-write under one exclusive span: concurrent writers can't
    /// clobber each other's mutation. Returns the post-mutation store.
    ///
    /// # Errors
    ///
    /// Returns an error on any persistence failure.
    fn update(&self, mutate: &mut dyn FnMut(&mut AgentsStore)) -> anyhow::Result<AgentsStore>;
}

/// Persistence for the shared tab-profiles config stored under XDG config.
pub trait TabProfilesRepo: Send + Sync {
    /// The stored value, or the empty default when missing/corrupt.
    fn load(&self) -> TabProfilesConfig;

    /// Persists `config` atomically.
    ///
    /// # Errors
    ///
    /// Returns an error on any persistence failure.
    fn save(&self, config: &TabProfilesConfig) -> anyhow::Result<()>;

    /// Read-modify-write under one exclusive span: concurrent writers can't
    /// clobber each other's mutation. Returns the post-mutation config.
    ///
    /// # Errors
    ///
    /// Returns an error on any persistence failure.
    fn update(
        &self,
        mutate: &mut dyn FnMut(&mut TabProfilesConfig),
    ) -> anyhow::Result<TabProfilesConfig>;
}

/// Resolves a Claude session's current title from its live-session registry.
pub trait TitleRegistry: Send + Sync {
    fn title_for(&self, session_id: &str) -> Option<String>;
}

/// The clock, as a port — handlers never read the system time directly.
pub trait Clock: Send + Sync {
    fn now(&self) -> OffsetDateTime;
}

/// The multiplexer capability the sessions vertical needs: the current LIVE
/// multiplexer session names. Parsing and shelling out stay in `infra`.
pub trait Mux: Send + Sync {
    fn list_sessions(&self) -> Vec<String>;
}

impl<T: Mux + ?Sized> Mux for std::sync::Arc<T> {
    fn list_sessions(&self) -> Vec<String> {
        (**self).list_sessions()
    }
}

/// The managed-repo manifest capability the terminal vertical needs.
pub trait RepoSource: Send + Sync {
    fn list_repos(&self) -> Vec<Repo>;
}

impl<T: RepoSource + ?Sized> RepoSource for std::sync::Arc<T> {
    fn list_repos(&self) -> Vec<Repo> {
        (**self).list_repos()
    }
}

/// The transcript capability the sessions vertical needs: from a tracked
/// record, resolve the native Claude transcript iff it currently exists.
pub trait TranscriptProbe: Send + Sync {
    fn probe(&self, record: &AgentRecord) -> Option<PathBuf>;
}

/// The local filesystem capability the Files vertical needs.
pub trait FileSystem: Send + Sync {
    fn home_dir(&self) -> Option<PathBuf>;
    fn canonicalize(&self, path: &Path) -> Result<PathBuf, FileSystemError>;
    fn metadata(&self, path: &Path) -> Result<FileMetadata, FileSystemError>;
    fn read_dir(&self, path: &Path) -> Result<Vec<FileDirectoryEntry>, FileSystemError>;
    fn read(&self, path: &Path) -> Result<Vec<u8>, FileSystemError>;
}

/// The coarse status class the HTTP edge maps onto response codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileSystemErrorKind {
    NotFound,
    PermissionDenied,
    Unexpected,
}

/// One adapter-reported filesystem failure with its user-visible message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileSystemError {
    pub kind: FileSystemErrorKind,
    pub message: String,
}

impl FileSystemError {
    #[must_use]
    pub fn new(kind: FileSystemErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }
}

/// Resolved target metadata for one file or directory path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileMetadata {
    pub is_dir: bool,
    pub is_file: bool,
    pub len: u64,
    pub modified: Option<SystemTime>,
}

/// One best-effort directory entry. A broken symlink or unreadable target keeps
/// the row but carries no resolved metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileDirectoryEntry {
    pub name: String,
    pub is_symlink: bool,
    pub metadata: Option<FileMetadata>,
}

/// One live terminal child on a PTY, as the bridge consumes it. Explicit
/// `shutdown` is the primary teardown (detach gracefully, reap); `Drop` on the
/// concrete type is the safety net.
pub trait ShellSession: Send {
    /// The output reader, takeable once; the bridge's blocking reader thread owns it.
    fn take_reader(&mut self) -> Option<Box<dyn std::io::Read + Send>>;
    /// A clone of the input sink; bytes land on the PTY via the write thread.
    /// Clones returned by `input` must be dropped before `shutdown` is called,
    /// or the write-thread join inside `shutdown` will wait on them forever.
    fn input(&self) -> std::sync::mpsc::Sender<Vec<u8>>;
    fn resize(&self, cols: u16, rows: u16);
    /// The child's OS pid while the session is live, for out-of-band
    /// inspection (e.g. reading its cwd). `None` once torn down or if the
    /// platform cannot report it.
    fn child_pid(&self) -> Option<u32>;
    /// Graceful, reaping teardown: terminate politely, wait briefly, force-kill
    /// as fallback, and always reap the child.
    fn shutdown(self: Box<Self>);
}

/// The terminal vertical's runtime capability: what is live, and open a plan.
/// All multiplexer/shell knowledge lives behind this port in `infra`.
pub trait ShellClient: Send + Sync {
    /// Names of currently RUNNING multiplexer sessions (never exited ones).
    fn live_sessions(&self) -> Vec<String>;
    /// Spawn the terminal child `plan` describes.
    ///
    /// # Errors
    ///
    /// Returns an error when the PTY or child cannot be spawned.
    fn open(&self, plan: &TerminalPlan) -> anyhow::Result<Box<dyn ShellSession>>;
}

impl<T: ShellClient + ?Sized> ShellClient for std::sync::Arc<T> {
    fn live_sessions(&self) -> Vec<String> {
        (**self).live_sessions()
    }

    fn open(&self, plan: &TerminalPlan) -> anyhow::Result<Box<dyn ShellSession>> {
        (**self).open(plan)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arc_dyn_ports_satisfy_the_traits() {
        struct FakeMux;
        impl Mux for FakeMux {
            fn list_sessions(&self) -> Vec<String> {
                vec!["s".into()]
            }
        }
        fn takes_mux<M: Mux>(m: &M) -> Vec<String> {
            m.list_sessions()
        }
        let mux: std::sync::Arc<dyn Mux> = std::sync::Arc::new(FakeMux);
        assert_eq!(takes_mux(&mux), vec!["s".to_string()]);
    }
}
