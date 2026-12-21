//! Composition root for the running server's dependencies and stream state.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Instant,
};

use axum::extract::FromRef;
use mimux_application::{
    ports::{AutostartManager, AutostartManagerError},
    terminal::quick_read::TerminalQuickReadSessions,
};
use mimux_infra::{
    fs::{CachedFileNameIndexes, GitIgnoreFileVisibility, LocalFileSystem},
    pty::ChildSpec,
    tmux::Tmux,
};
use mimux_models::{ProfileId, TerminalShellLifecycle, apps::AppId};
use tokio::sync::{broadcast, watch};

use crate::{
    agents::AgentMonitor,
    app_items::{AppItemsMonitor, AppItemsTiming},
    catalog_revisions::{Catalog, CatalogLedger},
    claude_usage::ClaudeUsageMonitor,
    file_operations::FileOperationAdmission,
    phone_card::PhoneCardMonitor,
    remote_hosts::RemoteHosts,
    resource_monitors::ResourceMonitors,
};

pub type DynTerminal = Arc<dyn mimux_application::ports::TerminalClient>;

const COMMITTED_CHANGES_CAPACITY: usize = 64;

/// Names the stored state that a committed write changed.
///
/// Live views reload when a change touches the state they derive from: profile terminal tab
/// watchers follow their profile's membership, the project catalog, and shared project tabs;
/// attention pushes follow the project catalog and push subscriptions; catalog watchers follow
/// profiles, projects, and terminal configuration.
#[derive(Clone, Copy, Debug)]
pub(crate) enum CommittedChange {
    /// One profile's project membership, or its deletion.
    ProfileMembership(ProfileId),
    /// Profile creation, name, appearance, layout or file-filter selection, or the shared active
    /// profile; none of these change saved tabs.
    ProfileSettings,
    /// Any project mutation.
    ProjectCatalog,
    /// Saved terminal tabs, shared by every profile containing their project.
    ProjectTerminalTabs,
    PushSubscriptions,
    SystemSettings,
    /// Terminal actions, layouts, keybars, command menus, or controls.
    TerminalConfiguration,
}

impl CommittedChange {
    /// The catalog clients cache that the change moves, if any.
    const fn catalog(self) -> Option<Catalog> {
        match self {
            Self::ProfileMembership(_) | Self::ProfileSettings => Some(Catalog::Profiles),
            Self::ProjectCatalog => Some(Catalog::Projects),
            Self::TerminalConfiguration => Some(Catalog::TerminalConfiguration),
            Self::ProjectTerminalTabs | Self::PushSubscriptions | Self::SystemSettings => None,
        }
    }
}

#[derive(Clone)]
pub(crate) struct CommittedChanges {
    sender: broadcast::Sender<CommittedChange>,
    project_catalogue: watch::Sender<u64>,
    catalogs: Arc<Mutex<CatalogLedger>>,
}

impl Default for CommittedChanges {
    fn default() -> Self {
        let (sender, _) = broadcast::channel(COMMITTED_CHANGES_CAPACITY);
        Self {
            sender,
            project_catalogue: watch::Sender::new(0),
            catalogs: Arc::new(Mutex::new(CatalogLedger::start())),
        }
    }
}

impl CommittedChanges {
    /// Advances the catalog the change moves before announcing it, so a watcher woken by the
    /// announcement reads the new revision.
    pub(crate) fn publish(&self, change: CommittedChange) {
        if let Some(catalog) = change.catalog() {
            self.catalogs().record(catalog, Instant::now());
            // A module can serve a cached read as soon as the write returns.
            if matches!(catalog, Catalog::Projects | Catalog::Profiles) {
                self.project_catalogue
                    .send_modify(|generation| *generation = generation.wrapping_add(1));
            }
        }
        let _ = self.sender.send(change);
    }

    pub(crate) fn catalogs(&self) -> MutexGuard<'_, CatalogLedger> {
        self.catalogs.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn subscribe_catalogue_changes(&self) -> watch::Receiver<u64> {
        self.project_catalogue.subscribe()
    }

    pub(crate) fn subscribe(&self) -> broadcast::Receiver<CommittedChange> {
        self.sender.subscribe()
    }
}

#[derive(Clone, Debug)]
pub enum ConfiguredAutostartManager {
    Native(mimux_infra::autostart::NativeAutostartManager),
    None(mimux_infra::hermetic::NullAutostartManager),
}

impl AutostartManager for ConfiguredAutostartManager {
    async fn set_enabled(&self, enabled: bool) -> Result<(), AutostartManagerError> {
        match self {
            Self::Native(manager) => manager.set_enabled(enabled).await,
            Self::None(manager) => manager.set_enabled(enabled).await,
        }
    }
}

/// Holds dependencies shared by terminal WebTransport handlers.
#[derive(Clone)]
pub struct StreamState {
    pub(crate) spec: ChildSpec,
    pub(crate) cwd: PathBuf,
}

impl StreamState {
    #[must_use]
    pub fn new(spec: ChildSpec, cwd: PathBuf) -> Self {
        Self { spec, cwd }
    }
}

/// Dependencies composed for gRPC operations and terminal streams.
#[derive(Clone)]
pub struct AppState {
    pub(crate) terminal_activity: Option<crate::terminal_activity::TerminalActivityMonitor>,
    pub(crate) file_system: LocalFileSystem,
    pub(crate) project_file_visibility: GitIgnoreFileVisibility<LocalFileSystem>,
    /// The file-name indexes of panes' directories, which find files named without their folder.
    pub(crate) file_name_indexes: Arc<CachedFileNameIndexes>,
    pub(crate) file_operations: FileOperationAdmission,
    pub(crate) upload_sessions: mimux_application::files::upload_sessions::UploadSessions,
    pub(crate) upload_staging: mimux_infra::fs::UploadStagingDirectory,
    pub(crate) database: sqlx::SqlitePool,
    pub(crate) db: mimux_infra::app_db::SqliteAppDb,
    /// This machine's name, which its saved tabs carry in the database.
    pub(crate) local_machine: mimux_models::MachineName,
    pub(crate) autostart: ConfiguredAutostartManager,
    pub(crate) push: mimux_infra::web_push::WebPushGateway,
    pub(crate) committed_changes: CommittedChanges,
    pub(crate) recent_file_sessions: TerminalQuickReadSessions,
    /// Inspects tmux panes for activity; present only for the tmux lifecycle.
    pub(crate) terminal_activity_client: Option<Tmux>,
    /// Follows herdr-core's events for activity; present only for the herdr-core lifecycle.
    pub(crate) herdr_core_activity: Option<mimux_infra::herdr_core::HerdrCoreActivity>,
    /// The panes callers list, read, and type into, and agents run in; absent for the
    /// direct-shell lifecycle.
    pub(crate) local_panes: Option<crate::mux::LocalPanes>,
    pub(crate) terminal: DynTerminal,
    pub(crate) active_terminal_shell_lifecycle: TerminalShellLifecycle,
    pub(crate) stream: StreamState,
    pub(crate) remote_hosts: RemoteHosts,
    pub(crate) agents: AgentMonitor,
    /// The tasks module, which the agent monitor shares to name agents' tasks.
    pub(crate) task_tracker: crate::tasks_module::ModuleTaskTracker,
    /// The tasks module once it started.
    pub(crate) tasks: crate::tasks_module::TasksSlot,
    /// The git module's branch watches once it started.
    pub(crate) git: crate::git_module::GitSlot,
    pub(crate) claude_usage: ClaudeUsageMonitor,
    pub(crate) usage_display: crate::usage_display::UsageDisplayFollower,
    pub(crate) phone_card: PhoneCardMonitor,
    /// The local apps the configuration listed at startup.
    pub(crate) apps: Arc<mimux_models::apps::LocalApps>,
    pub(crate) app_sockets: mimux_infra::apps::LocalAppSocketClient,
    pub(crate) app_starter: mimux_infra::apps::LocalAppProcesses,
    pub(crate) app_starts: mimux_application::apps::app_starts::AppStarts,
    /// Each app's in-flight frame requests, bounded apart from the shared RPC admission.
    pub(crate) app_admissions: Arc<HashMap<AppId, Arc<tokio::sync::Semaphore>>>,
    pub(crate) app_items: AppItemsMonitor,
    pub(crate) resource_monitors: ResourceMonitors,
    /// The transcript index, absent when its database could not be opened.
    pub(crate) agent_transcripts: Option<crate::agent_transcripts::AgentTranscripts>,
    /// What the server exchanged with each client, which resource monitors read.
    pub(crate) traffic: crate::traffic::TrafficAccounting,
    /// The workspace store's change sequence, which streams to peers follow.
    pub(crate) workspace: crate::workspace_replication::WorkspaceReplication,
    /// What holds this machine's sleep off, and the terminal input that holds its idle suspend
    /// off.
    pub(crate) sleep_holds: crate::sleep_hold::SleepHoldState,
    /// The wake relay's certificates as this machine last read them.
    pub(crate) wake_relay_certificates: crate::wake_relay_certificates::WakeRelayCertificateList,
    /// The Android app's build the server offers phones; without it the server offers none.
    pub(crate) android_app_releases:
        Option<mimux_infra::android_app_releases::AndroidAppReleaseDirectory>,
}

impl AppState {
    #[must_use]
    #[expect(
        clippy::too_many_arguments,
        reason = "the process root supplies each adapter the shared state composes"
    )]
    pub fn new(
        database: sqlx::SqlitePool,
        local_machine: mimux_models::MachineName,
        autostart: ConfiguredAutostartManager,
        push: mimux_infra::web_push::WebPushGateway,
        stream: StreamState,
        terminal_activity_client: Option<Tmux>,
        herdr_core_activity: Option<mimux_infra::herdr_core::HerdrCoreActivity>,
        terminal: DynTerminal,
        active_terminal_shell_lifecycle: TerminalShellLifecycle,
        upload_staging: mimux_infra::fs::UploadStagingDirectory,
    ) -> Self {
        let file_system = LocalFileSystem;
        let tasks = crate::tasks_module::TasksSlot::default();
        let task_tracker = crate::tasks_module::ModuleTaskTracker(tasks.clone());
        let local_panes = match (&terminal_activity_client, &herdr_core_activity) {
            (Some(tmux), _) => Some(crate::mux::LocalPanes::Tmux(tmux.clone())),
            (None, Some(activity)) => Some(crate::mux::LocalPanes::HerdrCore(activity.clone())),
            (None, None) => None,
        };
        Self {
            terminal_activity: (cfg!(any(target_os = "linux", target_os = "macos"))
                && (terminal_activity_client.is_some() || herdr_core_activity.is_some()))
            .then(crate::terminal_activity::TerminalActivityMonitor::new),
            project_file_visibility: GitIgnoreFileVisibility::new(file_system),
            file_name_indexes: Arc::default(),
            file_system,
            file_operations: FileOperationAdmission::default(),
            upload_sessions: mimux_application::files::upload_sessions::UploadSessions::default(),
            upload_staging,
            db: mimux_infra::app_db::SqliteAppDb::new(database.clone()),
            database,
            local_machine,
            autostart,
            push,
            committed_changes: CommittedChanges::default(),
            recent_file_sessions: TerminalQuickReadSessions::default(),
            terminal_activity_client,
            herdr_core_activity,
            local_panes,
            terminal,
            active_terminal_shell_lifecycle,
            stream,
            remote_hosts: RemoteHosts::new(Vec::new(), mimux_infra::ssh::SshRemoteHosts::default()),
            agents: AgentMonitor::new(
                None,
                RemoteHosts::new(Vec::new(), mimux_infra::ssh::SshRemoteHosts::default()),
                task_tracker.clone(),
                None,
                None,
                mimux_infra::agent_processes::AgentHomes::default(),
                None,
            ),
            task_tracker,
            tasks,
            git: crate::git_module::GitSlot::default(),
            claude_usage: ClaudeUsageMonitor::new(Vec::new(), None, None),
            usage_display: crate::usage_display::UsageDisplayFollower::new(None),
            phone_card: PhoneCardMonitor::new(None),
            apps: Arc::default(),
            app_sockets: mimux_infra::apps::LocalAppSocketClient,
            app_starter: mimux_infra::apps::LocalAppProcesses::direct(PathBuf::from("/")),
            app_starts: mimux_application::apps::app_starts::AppStarts::default(),
            app_admissions: Arc::default(),
            app_items: AppItemsMonitor::new(Arc::default(), AppItemsTiming::CONTRACT),
            resource_monitors: ResourceMonitors::disabled(),
            agent_transcripts: None,
            traffic: crate::traffic::TrafficAccounting::default(),
            workspace: crate::workspace_replication::WorkspaceReplication::default(),
            sleep_holds: crate::sleep_hold::SleepHoldState::default(),
            wake_relay_certificates:
                crate::wake_relay_certificates::WakeRelayCertificateList::default(),
            android_app_releases: None,
        }
    }

    /// Offers phones the Android app's build that `directory` holds.
    #[must_use]
    pub(crate) fn with_android_app_releases(
        mut self,
        directory: mimux_infra::android_app_releases::AndroidAppReleaseDirectory,
    ) -> Self {
        self.android_app_releases = Some(directory);
        self
    }

    /// Records resource monitors under `directory`, attributing usage to the sessions of the
    /// tmux server or herdr-core core this state inspects.
    #[must_use]
    pub(crate) fn with_resource_monitors(mut self, directory: PathBuf) -> Self {
        use mimux_infra::{herdr_core, resource_monitors::ResourceMultiplexer};

        let multiplexer = match (&self.terminal_activity_client, &self.herdr_core_activity) {
            (Some(tmux), _) => Some(ResourceMultiplexer::Tmux(tmux.clone())),
            (None, Some(_)) => Some(ResourceMultiplexer::HerdrCore(
                herdr_core::HerdrCoreResources::at(herdr_core::default_core_socket_path()),
            )),
            (None, None) => None,
        };
        self.resource_monitors =
            ResourceMonitors::new(directory, multiplexer, self.traffic.clone());
        self
    }

    /// Fronts the configured local apps, starting them through `starter`.
    #[must_use]
    pub(crate) fn with_apps(
        mut self,
        apps: mimux_models::apps::LocalApps,
        starter: mimux_infra::apps::LocalAppProcesses,
    ) -> Self {
        self.app_admissions = Arc::new(
            apps.iter()
                .map(|app| {
                    (
                        app.id.clone(),
                        Arc::new(tokio::sync::Semaphore::new(
                            crate::http::apps::APP_REQUESTS_IN_FLIGHT_MAX,
                        )),
                    )
                })
                .collect(),
        );
        self.apps = Arc::new(apps);
        self.app_items = AppItemsMonitor::new(Arc::clone(&self.apps), AppItemsTiming::CONTRACT);
        self.app_starter = starter;
        self
    }

    /// Lists and attaches the sessions of the configured SSH hosts through `client`, waiting
    /// between attempts at them as `timer_divisor` shortens, and wakes those with a wake target,
    /// reading this box's networks from `local_networks_file` when given, else from the kernel, and
    /// keeps their home addresses in `home_address_file` between runs.
    #[must_use]
    pub(crate) fn with_remote_hosts(
        mut self,
        configured: crate::remote_hosts::ConfiguredRemoteHosts,
        client: mimux_infra::ssh::SshRemoteHosts,
        timer_divisor: crate::remote_hosts::RemoteHostTimerDivisor,
        local_networks_file: Option<PathBuf>,
        home_address_file: mimux_infra::remote_host_home_addresses::RemoteHostHomeAddressFile,
    ) -> Self {
        let crate::remote_hosts::ConfiguredRemoteHosts {
            hosts,
            wake_targets,
            wake_relay,
        } = configured;
        self.remote_hosts = RemoteHosts::new(hosts.hosts, client)
            .with_upstream(hosts.upstream)
            .with_timer_divisor(timer_divisor)
            .with_local_networks(
                local_networks_file
                    .map_or_default(mimux_infra::local_networks::LocalNetworkSource::Listed),
            )
            .with_wake_targets(wake_targets)
            .with_wake_relay(wake_relay)
            .with_home_addresses(home_address_file);
        self
    }

    /// Follows the agents in this machine's panes and the configured hosts' agents, raising
    /// attention through the terminal activity monitor and naming their tasks through the task
    /// tracker, and keeps this host's threads in `store`, the application database's agent
    /// store as it opened, replaying the reports spooled at `report_spool`. Call after
    /// [`Self::with_remote_hosts`].
    #[must_use]
    pub(crate) fn with_agents(
        mut self,
        store: mimux_application::agents::open_agent_store::OpenedAgentStore,
        report_spool: PathBuf,
        homes: mimux_infra::agent_processes::AgentHomes,
        turn_question_detector: Option<
            mimux_infra::agent_turn_questions::ClaudeTurnQuestionDetector,
        >,
    ) -> Self {
        self.agents = AgentMonitor::new(
            self.local_panes.clone(),
            self.remote_hosts.clone(),
            self.task_tracker.clone(),
            self.terminal_activity
                .as_ref()
                .map(crate::terminal_activity::TerminalActivityMonitor::agent_attention),
            Some(crate::agents::AgentThreadsStore {
                db: self.db.clone(),
                identity: store.identity,
                restored: store.threads,
                report_spool,
            }),
            homes,
            turn_question_detector,
        );
        self
    }

    /// Answers the demo's sample agents through `terminal`. Call after [`Self::with_agents`].
    #[must_use]
    pub(crate) fn with_sample_agents(
        mut self,
        terminal: Option<crate::demo::SampleAgentTerminal>,
    ) -> Self {
        self.agents = self.agents.with_sample_terminal(terminal);
        self
    }

    #[must_use]
    pub(crate) fn with_agent_transcripts(
        mut self,
        transcripts: Option<crate::agent_transcripts::AgentTranscripts>,
    ) -> Self {
        self.agent_transcripts = transcripts;
        self
    }

    /// Follows the usage of `accounts` through `client`, and of the homes status lines report,
    /// with `default_home` for a session that names none.
    #[must_use]
    pub(crate) fn with_claude_usage(
        mut self,
        accounts: Vec<mimux_models::claude_usage::ClaudeAccount>,
        client: Option<crate::claude_usage::ConfiguredClaudeUsageClient>,
        default_home: Option<mimux_models::agents::ClaudeHome>,
    ) -> Self {
        self.claude_usage = ClaudeUsageMonitor::new(accounts, client, default_home);
        self
    }

    /// Publishes the card on the owner's phone through `publisher`, or not at all without one.
    #[must_use]
    pub(crate) fn with_phone_card(
        mut self,
        publisher: Option<mimux_infra::pushward::PushWard>,
    ) -> Self {
        self.phone_card = PhoneCardMonitor::new(publisher);
        self
    }

    /// Follows the account choice native surfaces save in `file`.
    #[must_use]
    pub(crate) fn with_usage_display(
        mut self,
        file: Option<mimux_infra::usage_display::UsageDisplayFile>,
    ) -> Self {
        self.usage_display = crate::usage_display::UsageDisplayFollower::new(file);
        self
    }
}

impl FromRef<AppState> for StreamState {
    fn from_ref(state: &AppState) -> Self {
        state.stream.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::{CommittedChange, CommittedChanges};

    #[test]
    fn module_catalogues_are_invalidated_before_publish_returns() {
        let commits = CommittedChanges::default();
        let mut changes = commits.subscribe_catalogue_changes();
        let writer = commits.clone();

        commits.publish(CommittedChange::TerminalConfiguration);
        assert!(matches!(changes.has_changed(), Ok(false)));
        for change in [
            CommittedChange::ProjectCatalog,
            CommittedChange::ProfileSettings,
        ] {
            writer.publish(change);
            assert!(matches!(changes.has_changed(), Ok(true)));
            changes.mark_unchanged();
        }
    }
}
