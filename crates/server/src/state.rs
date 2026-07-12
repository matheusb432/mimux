//! Composition root: the cqrsy mediators, built from concrete `infra`
//! adapters. Each process entry point carries its own mediator holding exactly
//! the operations it dispatches — the `sapp-serve hook` subprocess fires only
//! the tracking commands, and the running server only the HTTP operations, so
//! there is zero overlap and no dead fields.

use std::path::PathBuf;

use application::{
    files::{
        list::{ListDir, ListDirHandler},
        read::{ReadFile, ReadFileHandler},
    },
    sessions::{
        list::{GetSessions, GetSessionsHandler},
        resolve::{ResolveSession, ResolveSessionHandler},
    },
    tab_profiles::{
        add_tab::{AddActiveTab, AddActiveTabHandler},
        get::{GetTabProfiles, GetTabProfilesHandler},
        replace::{ReplaceTabProfiles, ReplaceTabProfilesHandler},
        set_active::{SetActiveTabProfile, SetActiveTabProfileHandler},
    },
    terminal::{
        child::ChildSpec,
        resolve_open::{ResolveTerminalOpen, ResolveTerminalOpenHandler},
    },
    tracking::{
        record_end::{RecordSessionEnd, RecordSessionEndHandler},
        record_start::{RecordSessionStart, RecordSessionStartHandler},
        record_stop::{RecordStop, RecordStopHandler},
    },
};
use axum::extract::FromRef;
use infra::{
    agents_file::FileAgentsRepo, claude_registry::ClaudeTitles, clock::SystemClock,
    fs::LocalFileSystem, tab_profiles_file::FileTabProfilesRepo,
    transcript::probe::NativeTranscriptProbe,
};

/// Type-erased [`application::ports::Mux`] — the running server picks the
/// concrete adapter (real zellij or the hermetic null) at startup.
pub type DynMux = std::sync::Arc<dyn application::ports::Mux>;
/// Type-erased [`application::ports::ShellClient`]; see [`DynMux`].
pub type DynShell = std::sync::Arc<dyn application::ports::ShellClient>;
/// Type-erased [`application::ports::RepoSource`]; see [`DynMux`].
pub type DynRepos = std::sync::Arc<dyn application::ports::RepoSource>;

/// The `sapp-serve hook` process's adapters: the tracked-agents store at
/// `state_path` plus the Claude live-session registry at `registry_dir`
/// (`None` when no registry dir resolved — every title lookup misses).
pub struct HookDeps {
    repo: FileAgentsRepo,
    registry: ClaudeTitles,
    clock: SystemClock,
}

impl HookDeps {
    #[must_use]
    pub fn new(state_path: PathBuf, registry_dir: Option<PathBuf>) -> Self {
        Self {
            repo: FileAgentsRepo { path: state_path },
            registry: ClaudeTitles { dir: registry_dir },
            clock: SystemClock,
        }
    }
}

cqrsy::mediator! {
    /// The `sapp-serve hook` process's mediator: the three tracking commands,
    /// each handler sharing one [`FileAgentsRepo`]/[`ClaudeTitles`]/[`SystemClock`].
    #[derive(Clone)]
    pub struct HookMediator from HookDeps {
        state {
            repo: FileAgentsRepo,
            registry: ClaudeTitles,
            clock: SystemClock,
        }
        handlers {
            RecordSessionStart => start: RecordSessionStartHandler<FileAgentsRepo, ClaudeTitles, SystemClock>,
            RecordStop => stop: RecordStopHandler<FileAgentsRepo, ClaudeTitles, SystemClock>,
            RecordSessionEnd => end: RecordSessionEndHandler<FileAgentsRepo, ClaudeTitles, SystemClock>,
        }
    }
}

/// The running server's adapters, one per HTTP operation dependency. `mux`,
/// `shell`, and `repos` are type-erased ([`DynMux`]/[`DynShell`]/[`DynRepos`])
/// so the caller can pick real zellij/loom adapters or the hermetic null
/// adapters at startup — see `main::run_serve`.
pub struct AppDeps {
    repo: FileAgentsRepo,
    mux: DynMux,
    probe: NativeTranscriptProbe,
    clock: SystemClock,
    fs: LocalFileSystem,
    tab_profiles: FileTabProfilesRepo,
    shell: DynShell,
    repos: DynRepos,
}

impl AppDeps {
    #[must_use]
    pub fn new(
        state_path: PathBuf,
        tab_profiles_path: PathBuf,
        mux: DynMux,
        shell: DynShell,
        repos: DynRepos,
    ) -> Self {
        Self {
            repo: FileAgentsRepo { path: state_path },
            mux,
            probe: NativeTranscriptProbe,
            clock: SystemClock,
            fs: LocalFileSystem,
            tab_profiles: FileTabProfilesRepo {
                path: tab_profiles_path,
            },
            shell,
            repos,
        }
    }
}

cqrsy::mediator! {
    /// The running server's mediator: one handler field per HTTP operation.
    #[derive(Clone)]
    pub struct AppMediator from AppDeps {
        state {
            repo: FileAgentsRepo,
            mux: DynMux,
            probe: NativeTranscriptProbe,
            clock: SystemClock,
            fs: LocalFileSystem,
            tab_profiles: FileTabProfilesRepo,
            shell: DynShell,
            repos: DynRepos,
        }
        handlers {
            GetSessions => list: GetSessionsHandler<FileAgentsRepo, DynMux, NativeTranscriptProbe, SystemClock>,
            ResolveSession => resolve: ResolveSessionHandler<FileAgentsRepo, NativeTranscriptProbe>,
            ListDir => list_dir: ListDirHandler<LocalFileSystem>,
            ReadFile => read_file: ReadFileHandler<LocalFileSystem>,
            GetTabProfiles => get_tab_profiles: GetTabProfilesHandler<FileTabProfilesRepo>,
            ReplaceTabProfiles => replace_tab_profiles: ReplaceTabProfilesHandler<FileTabProfilesRepo>,
            SetActiveTabProfile => set_active_tab_profile: SetActiveTabProfileHandler<FileTabProfilesRepo>,
            AddActiveTab => add_active_tab: AddActiveTabHandler<FileTabProfilesRepo>,
            ResolveTerminalOpen => resolve_terminal: ResolveTerminalOpenHandler<DynShell, DynRepos, LocalFileSystem>,
        }
    }
}

#[derive(Clone)]
pub struct StreamState {
    pub spec: ChildSpec,
    pub cwd: PathBuf,
    pub shell: DynShell,
    /// Name-keyed session hubs, lifted above the WebSocket connection so a
    /// reconnecting rich client resumes into the same monotonic seq space.
    pub registry: std::sync::Arc<infra::registry::SessionRegistry>,
    /// The tracked-agents store, read at rich teardown to reclaim a hub once its
    /// session has ended (the hook subprocess writes `Ended` here).
    pub repo: FileAgentsRepo,
}

#[derive(Clone)]
pub struct AppState {
    pub mediator: AppMediator,
    pub stream: StreamState,
}

impl FromRef<AppState> for AppMediator {
    fn from_ref(state: &AppState) -> Self {
        state.mediator.clone()
    }
}

impl FromRef<AppState> for StreamState {
    fn from_ref(state: &AppState) -> Self {
        state.stream.clone()
    }
}
