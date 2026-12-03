//! The desktop task: follows the selected profile's saved tabs and drives the window through
//! [`ShellCommand`]s in-process.
//!
//! [`DesktopTask::start`] connects and selects the profile before the window opens, so startup
//! failures print like other launch errors. [`DesktopTask::run`] then answers [`ShellEvent`]s,
//! server updates, settings pickers' [`requests`], and the window's [`appearance`] editor on the
//! caller's Tokio runtime until the window closes. A failed picker request leaves its message in
//! the window's [`DesktopStatus`] and the desktop carries on.

pub(crate) mod agents;
pub mod appearance;
pub(crate) mod catalog_editor;
pub(crate) mod catalog_refresh;
pub mod client;
pub(crate) mod host_wakes;
pub(crate) mod renderer;
pub mod requests;
pub(crate) mod server_updates;
pub(crate) mod settings;
mod task_picker;
pub(crate) mod uploads;

use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

use anyhow::Context as _;
use mimux_application::ghostty::{
    Desktop, DesktopEvent, DesktopSubscription, apply_desktop_event, change_desktop_profile,
    execute_desktop_action::{self, ExecuteDesktopAction},
    initialize_desktop::{self, InitializeDesktop},
    kill_desktop_session,
    move_desktop_tabs::{self, MoveDesktopTabs},
    open_available_desktop_session::{self, OpenedAvailableSession},
    open_desktop_session::{self, OpenDesktopSession},
    ports::DesktopClient as _,
    refresh_desktop_catalog,
    select_desktop_profile::{self, SelectDesktopProfile},
};
use mimux_models::{
    HostSession, Profile, ProfileId, RemoteHost, ScratchSessionBase, SessionName,
    TerminalTabTitleMode,
    connections::ConfiguredServerPort,
    ghostty::{InheritedAppearance, PreviewOwner},
    terminal_activity::{TerminalActivitySnapshot, TerminalActivitySubscriptions},
    terminal_catalog::TerminalCatalog,
};
use mimux_wire::ghostty::State;
use tokio::{
    sync::{mpsc, watch},
    task::JoinHandle,
};

use self::{
    appearance::{
        AppearanceEditor, AppearanceRequest, AppearanceRequestKind, AppearanceRequests,
        AwaitingAppearanceRequests, change_watch::SharedAppearanceWatch, shared,
    },
    catalog_refresh::CatalogRefresh,
    client::RpcDesktopClient,
    host_wakes::DesktopHostWakes,
    renderer::ShellRenderer,
    requests::{DesktopRequest, DesktopRequests, PickerAction},
    server_updates::{AgentsInterest, HeldCatalog, Interests, ServerUpdate},
    settings::DesktopSettingsFile,
    task_picker::{StartedTaskSession, TaskDrafts},
};
use crate::{
    controller::{PublishedOnce, ServerFollower, replace_if_changed},
    server_access::ServerAccess,
    task_picker_state::TaskPickerStateFile,
    window_shell::{
        DesktopStatus, ProfileChoice, RequestedProfile, ScratchFolder, ShellCommand, ShellEvent,
        agents::{AgentOutcome, AgentReply, AgentRequest},
        catalog_editor::{CatalogEditorReply, CatalogEditorRequest},
        palette::{PaletteOutcome, PaletteReply, PaletteRequest, PaletteRequestKind},
    },
};

/// New sessions waiting for their tabs; the task picker runs one dispatch at a time.
const TASK_SESSION_CAPACITY: usize = 4;
/// How often a task checks that the preview it shows still has its processes, so that, with a
/// window's reload settling after it, a preview whose owner stopped ends within a second.
const PREVIEW_LIVENESS_INTERVAL: Duration = Duration::from_millis(250);

/// What the desktop needs from the composition root.
pub struct DesktopOptions {
    pub access: ServerAccess,
    pub port: ConfiguredServerPort,
    /// A profile name or id from `--profile`; without one, the remembered profile, then the
    /// server's active profile.
    pub profile: Option<String>,
    /// Mimux's configuration file; the desktop keeps its settings and what the task picker
    /// remembers beside it under `gui/<port>/`.
    pub configuration: PathBuf,
    /// Reads the appearance the user's Ghostty configuration resolves to without the appearance
    /// choices. It reads files, so the desktop calls it off the runtime's workers.
    pub inherited: fn() -> InheritedAppearance,
}

/// An initialized desktop, ready to drive its window.
pub struct DesktopTask {
    access: ServerAccess,
    client: RpcDesktopClient,
    settings: DesktopSettingsFile,
    task_picker_state: TaskPickerStateFile,
    desktop: Desktop,
    read_inherited: fn() -> InheritedAppearance,
    requests: Option<DesktopRequests>,
    /// The owner of the appearance editor's previews: this process.
    editor_owner: PreviewOwner,
    appearance: Option<AppearanceRequests>,
    /// When the first reading of the catalog began.
    catalog_read_at: Instant,
    catalog_refresh: CatalogRefresh,
    host_wakes: DesktopHostWakes,
}

impl DesktopTask {
    /// Connects, checks the terminal lifecycle, selects the profile, and reads its catalog.
    pub async fn start(options: DesktopOptions) -> anyhow::Result<Self> {
        let client = RpcDesktopClient::connect(options.access.clone())
            .await
            .with_context(|| format!("connecting to the Mimux server on port {}", options.port))?;
        Self::start_with_settings(options, client, false).await
    }

    /// Initializes the quake's or Ask window's appearance editor on that window's `client`,
    /// without remembering a main-window profile.
    pub async fn start_appearance(
        options: DesktopOptions,
        client: RpcDesktopClient,
    ) -> anyhow::Result<Self> {
        Self::start_with_settings(options, client, true).await
    }

    async fn start_with_settings(
        options: DesktopOptions,
        client: RpcDesktopClient,
        keep_profile: bool,
    ) -> anyhow::Result<Self> {
        let DesktopOptions {
            access,
            port,
            profile,
            configuration,
            inherited: read_inherited,
        } = options;
        let mut settings = DesktopSettingsFile::new(&configuration, port);
        let task_picker_state = TaskPickerStateFile::new(&configuration, port);
        if keep_profile {
            settings.keep_profile();
        }
        let editor_owner = PreviewOwner::try_new(std::process::id())
            .context("the process id cannot own appearance previews")?;
        let catalog_read_at = Instant::now();
        let desktop = initialize_desktop::execute(
            InitializeDesktop {
                requested_profile: profile,
                inherited: read_inherited_appearance(read_inherited).await?,
            },
            &client,
            &settings,
        )
        .await?;
        Ok(Self {
            access,
            client,
            settings,
            task_picker_state,
            desktop,
            read_inherited,
            requests: None,
            editor_owner,
            appearance: None,
            catalog_read_at,
            catalog_refresh: CatalogRefresh::default(),
            host_wakes: DesktopHostWakes::default(),
        })
    }

    /// Answers settings pickers' `requests`, which the window's settings bus queues, while running.
    pub fn answer_requests(&mut self, requests: DesktopRequests) {
        self.requests = Some(requests);
    }

    /// Answers the editor that `awaiting` held for it, replacing the last editor, as
    /// [`Self::appearance_editor`] does.
    pub fn adopt_appearance_editor(&mut self, awaiting: AwaitingAppearanceRequests) {
        self.appearance = Some(awaiting.0);
    }

    /// The window's appearance editor, which previews as this process. The desktop answers one
    /// editor at a time, so a new one replaces the last.
    pub fn appearance_editor(&mut self) -> AppearanceEditor {
        let (editor, requests) = appearance::channel(
            self.editor_owner,
            &self.desktop.state(),
            self.desktop.saved_appearance(),
        );
        self.appearance = Some(requests);
        editor
    }

    /// Runs until the window reports [`ShellEvent::WindowClosing`] or drops its event sender,
    /// leaving saved tabs as they are. `commands` reaches the window shell on the GTK main thread;
    /// it first tells the window what the task picker remembered at the last launch.
    pub async fn run(
        mut self,
        commands: mpsc::Sender<ShellCommand>,
        events: mpsc::UnboundedReceiver<ShellEvent>,
    ) -> anyhow::Result<()> {
        let renderer = ShellRenderer::new(commands.clone());
        let (subscription, subscription_interest) = watch::channel(self.desktop.subscription());
        let (activity, activity_interest) =
            watch::channel(self.desktop.activity_subscriptions(None));
        let follower = follow(
            &self.access,
            subscription_interest,
            activity_interest,
            HeldCatalog::ReadAt(self.catalog_read_at),
        );
        let (task_sessions_sender, task_sessions) = mpsc::channel(TASK_SESSION_CAPACITY);
        let task_drafts = TaskDrafts::start(self.client.clone(), commands.clone());
        let mut window = WindowRequests {
            viewed: None,
            summarizing: None,
            palette_reply: None,
            catalog_editor_reply: None,
            commands,
            task_sessions: task_sessions_sender,
            task_drafts,
        };
        let mut published = Published::default();
        let mut sources = InputSources {
            events,
            follower,
            task_sessions,
            shared_appearance: self.watch_shared_appearance().await?,
            preview_liveness: preview_liveness_timer(),
            wake_checks: host_wakes::wake_check_timer(),
        };
        let shared = self.read_shared_appearance().await;
        self.report(shared);
        renderer
            .notify(ShellCommand::RestoreTaskPicker(
                self.remembered_task_picker(),
            ))
            .await;
        loop {
            self.host_wakes
                .follow(&self.desktop.catalog().remote_hosts, host_wakes::wake_now());
            self.publish(&mut published, window.palette_reply.take(), &renderer)
                .await;
            if let Some(reply) = window.catalog_editor_reply.take() {
                renderer.notify(ShellCommand::CatalogEditor(reply)).await;
            }
            let result = match self.next_input(&mut sources, published.previewing()).await {
                Input::Window(None | Some(ShellEvent::WindowClosing)) => break,
                Input::Window(Some(event)) => {
                    self.answer_window(event, &mut window, &renderer).await
                }
                Input::SharedAppearanceChanged => self.read_shared_appearance().await,
                Input::PreviewLiveness => {
                    self.end_preview_without_processes().await.unwrap_or(Ok(()))
                }
                Input::WakeCheck => self.check_woken_hosts(&renderer).await,
                Input::Server(update) => self.follow(update, &renderer).await,
                Input::CatalogRefresh => {
                    self.follow_catalog(&renderer).await;
                    Ok(())
                }
                Input::Request(request) => {
                    self.answer_request(request, &renderer).await;
                    Ok(())
                }
                Input::Editor(request) => self.answer_editor(request).await,
                Input::TaskSession(started) => {
                    self.open_task_session(started, &renderer).await;
                    Ok(())
                }
            };
            self.report(result);
            self.update_interests(&subscription, &activity, window.viewed.as_ref());
        }
        let follower = sources.into_follower();
        if let Some(summarizing) = window.summarizing {
            summarizing.abort();
        }
        window.task_drafts.drafting.abort();
        tokio::join!(self.end_preview(), follower.stop());
        Ok(())
    }

    /// Answers one of the window's events; the window closing ends the loop before it gets here.
    async fn answer_window(
        &mut self,
        event: ShellEvent,
        window: &mut WindowRequests,
        renderer: &ShellRenderer,
    ) -> anyhow::Result<()> {
        match event {
            ShellEvent::Viewed(session) => {
                window.viewed = session;
                Ok(())
            }
            ShellEvent::Closed { key, reason, .. } => {
                self.apply(DesktopEvent::Closed { key, reason }, renderer)
                    .await
            }
            ShellEvent::NewTab => self.apply(DesktopEvent::NewTab, renderer).await,
            ShellEvent::Open(open) => {
                open_desktop_session::execute(open, &mut self.desktop, &self.client, renderer).await
            }
            ShellEvent::MoveTabs(drop) => self.move_tabs(drop, renderer).await,
            ShellEvent::SelectProfile(profile) => self.select_profile(profile).await,
            ShellEvent::Kill(session) => self.kill(session, renderer).await,
            ShellEvent::SummarizeProfiles => {
                self.summarize_profiles(&mut window.summarizing, &window.commands);
                Ok(())
            }
            ShellEvent::Palette(request) => {
                window.palette_reply = Some(self.answer_palette(request, renderer).await);
                Ok(())
            }
            ShellEvent::CatalogEditor(request) => {
                self.answer_catalog_editor(request, window, renderer).await
            }
            ShellEvent::Upload(request) => {
                uploads::answer(&self.access, request, &window.commands);
                Ok(())
            }
            ShellEvent::Agent(request) => {
                self.answer_agent_panel(request, renderer, &window.commands)
                    .await;
                Ok(())
            }
            ShellEvent::TaskPicker(request) => {
                self.answer_task_picker(request, window);
                Ok(())
            }
            ShellEvent::StartScratch { host, folder, .. } => {
                self.start_shell_for_quake(host.as_ref(), &folder, renderer)
                    .await
            }
            ShellEvent::WakeHost(host) => {
                self.wake_host(host, renderer).await;
                Ok(())
            }
            ShellEvent::TryRemoteHosts => self.client.refresh_remote_hosts().await,
            ShellEvent::BranchesOpened => {
                self.client.refresh_project_branches().await;
                Ok(())
            }
            // The session window starts sessions in projects through its palette, a window that
            // keeps its own sessions lists them, and only the Ask window is summoned.
            ShellEvent::StartProjectShell { .. }
            | ShellEvent::OpenProjectSession { .. }
            | ShellEvent::RefreshSessions
            | ShellEvent::Summon(_)
            | ShellEvent::WindowClosing => Ok(()),
        }
    }

    /// Tells the server follower the profile and the sessions the window follows now.
    fn update_interests(
        &self,
        subscription: &watch::Sender<DesktopSubscription>,
        activity: &watch::Sender<TerminalActivitySubscriptions>,
        viewed: Option<&HostSession>,
    ) {
        replace_if_changed(subscription, self.desktop.subscription());
        replace_if_changed(activity, self.desktop.activity_subscriptions(viewed));
    }

    /// Answers the quake's or Ask window's editor without following or changing the main
    /// window's saved tabs, until `stop`, taking the tab title setting from `tab_title_modes`,
    /// which that window's task follows. Failing to follow the shared appearance is logged, once
    /// until the failure changes or ends, and the editor carries on, as the session window's
    /// desktop does; only failing to watch the shared appearance ends it early.
    pub async fn run_appearance(
        mut self,
        stop: tokio_util::sync::CancellationToken,
        mut tab_title_modes: watch::Receiver<TerminalTabTitleMode>,
    ) -> anyhow::Result<()> {
        let mut tab_title_modes_open = true;
        let shared_appearance = self.watch_shared_appearance().await?;
        let mut preview_liveness = preview_liveness_timer();
        let mut failures = FailureLog::default();
        let mut shared_result = Some(self.read_shared_appearance().await);
        loop {
            match shared_result.and_then(|result| failures.record(result)) {
                Some(FailureLogEntry::Failed(error)) => tracing::warn!(
                    error,
                    "the appearance editor could not follow the shared appearance"
                ),
                Some(FailureLogEntry::Recovered) => {
                    tracing::info!("the appearance editor follows the shared appearance again");
                }
                None => {}
            }
            let state = self.desktop.state();
            let previewing = state.preview_owner.is_some();
            if let Some(appearance) = &self.appearance {
                appearance.publish(&state, self.desktop.saved_appearance());
            }
            shared_result = tokio::select! {
                () = stop.cancelled() => break,
                request = next_editor_request(&mut self.appearance) => match request {
                    // The editor shows its own requests' failures.
                    Some(request) => {
                        self.answer_appearance_editor(request).await;
                        None
                    }
                    None => Some(self.release_appearance_editor().await),
                },
                changed = tab_title_modes.changed(), if tab_title_modes_open => {
                    match changed {
                        Ok(()) => {
                            let mode = *tab_title_modes.borrow_and_update();
                            self.desktop.synchronize_tab_title_mode(mode);
                        }
                        // The window's task stopped, which the window closing stops this next.
                        Err(_) => tab_title_modes_open = false,
                    }
                    None
                }
                () = shared_appearance.changed() => Some(self.read_shared_appearance().await),
                _ = preview_liveness.tick(), if previewing => {
                    self.end_preview_without_processes().await
                }
            };
        }
        self.end_preview().await;
        Ok(())
    }

    async fn watch_shared_appearance(&self) -> anyhow::Result<SharedAppearanceWatch> {
        SharedAppearanceWatch::start(shared::watched_files(&self.settings)?).await
    }

    async fn read_shared_appearance(&mut self) -> anyhow::Result<()> {
        self.change_shared_appearance(shared::Change::Read).await
    }

    async fn change_shared_appearance(&mut self, change: shared::Change) -> anyhow::Result<()> {
        shared::execute(&mut self.desktop, &self.settings, change).await
    }

    /// Reads the inherited appearance again, so pickers and the editor follow edits of the Ghostty
    /// configuration; the last appearance read stays when reading panicked.
    async fn refresh_inherited(&mut self) {
        if let Ok(inherited) = read_inherited_appearance(self.read_inherited).await {
            self.desktop.set_inherited(inherited);
        }
    }

    /// Reads the shared appearance, which ends the preview, once its processes are gone; `None`
    /// while they run.
    async fn end_preview_without_processes(&mut self) -> Option<anyhow::Result<()>> {
        if shared::preview_ended(&self.settings) {
            Some(self.read_shared_appearance().await)
        } else {
            None
        }
    }

    /// The next input; the preview liveness timer runs only while the desktop is `previewing`, and
    /// the wake checks only while a wake waits for its host.
    async fn next_input(&mut self, sources: &mut InputSources, previewing: bool) -> Input {
        let waking = self.host_wakes.waiting();
        tokio::select! {
            event = sources.events.recv() => Input::Window(event),
            Some(update) = sources.follower.next() => Input::Server(update),
            () = self.catalog_refresh.due() => Input::CatalogRefresh,
            Some(started) = sources.task_sessions.recv() => Input::TaskSession(started),
            Some(request) = next_request(&mut self.requests) => Input::Request(request),
            request = next_editor_request(&mut self.appearance) => Input::Editor(request),
            () = sources.shared_appearance.changed() => Input::SharedAppearanceChanged,
            _ = sources.preview_liveness.tick(), if previewing => Input::PreviewLiveness,
            _ = sources.wake_checks.tick(), if waking => Input::WakeCheck,
        }
    }

    /// Asks the server to send `host`'s wake packet for the window, which hears how it goes from
    /// the published wakes.
    async fn wake_host(&mut self, host: RemoteHost, renderer: &ShellRenderer) {
        if !self.host_wakes.start(&host) {
            return;
        }
        renderer
            .notify(ShellCommand::HostWakes(self.host_wakes.wakes().clone()))
            .await;
        let answer = self.client.wake_remote_host(&host).await;
        if let Err(error) = &answer {
            tracing::info!(
                host = %host,
                error = format!("{error:#}"),
                "the server did not send a wake packet"
            );
        }
        self.host_wakes
            .answered(&host, &answer, host_wakes::wake_now());
    }

    /// Asks the server to try the hosts again while a wake waits, so a host that woke is listed
    /// within seconds, and has the window say again how long the wake has taken.
    async fn check_woken_hosts(&mut self, renderer: &ShellRenderer) -> anyhow::Result<()> {
        let refreshed = self.client.refresh_remote_hosts().await;
        renderer
            .notify(ShellCommand::HostWakes(self.host_wakes.wakes().clone()))
            .await;
        refreshed
    }

    /// Tells the window about a changed status or catalog and then delivers the palette's
    /// `reply`, and tells settings pickers and the appearance editor about a changed state.
    async fn publish(
        &self,
        published: &mut Published,
        reply: Option<PaletteReply>,
        renderer: &ShellRenderer,
    ) {
        let state = self.desktop.state();
        published
            .status
            .notify(renderer, &desktop_status(&state), ShellCommand::Status)
            .await;
        published
            .catalog
            .notify(renderer, self.desktop.catalog(), ShellCommand::Catalog)
            .await;
        published
            .host_wakes
            .notify(renderer, self.host_wakes.wakes(), ShellCommand::HostWakes)
            .await;
        // After the catalog, so the palette lists what its request changed.
        if let Some(reply) = reply {
            renderer.notify(ShellCommand::Palette(reply)).await;
        }
        if published.state.as_ref() != Some(&state) {
            self.requests
                .iter()
                .for_each(DesktopRequests::notify_state_changed);
            if let Some(appearance) = &self.appearance {
                appearance.publish(&state, self.desktop.saved_appearance());
            }
            published.state = Some(state);
        }
    }

    /// A preview ends with the window, so the quake and the next launch load the saved choices.
    async fn end_preview(&mut self) {
        if let Err(error) = self
            .change_shared_appearance(shared::Change::ReleaseProcess)
            .await
        {
            tracing::warn!(
                error = format!("{error:#}"),
                "the saved appearance was not restored"
            );
        }
    }

    async fn apply(&mut self, event: DesktopEvent, renderer: &ShellRenderer) -> anyhow::Result<()> {
        apply_desktop_event::execute(
            event,
            &mut self.desktop,
            &mut self.client,
            renderer,
            &self.settings,
        )
        .await
    }

    /// Answers a settings picker with the desktop's state, or with the failure, which the status
    /// also shows. The inherited appearance is read again first, so the picker follows edits of
    /// the Ghostty configuration.
    async fn answer_request(&mut self, request: DesktopRequest, renderer: &ShellRenderer) {
        self.refresh_inherited().await;
        let result = match request.action {
            PickerAction::Appearance(change) => self.change_shared_appearance(change).await,
            PickerAction::Desktop(action) => match self.read_shared_appearance().await {
                Ok(()) => {
                    execute_desktop_action::execute(
                        action,
                        &mut self.desktop,
                        &mut self.client,
                        renderer,
                        &self.settings,
                    )
                    .await
                }
                Err(error) => Err(error),
            },
        };
        let answer = match result {
            Ok(()) => Ok(self.desktop.state()),
            Err(error) => {
                self.desktop.report_error(&error);
                Err(format!("{error:#}"))
            }
        };
        let _ = request.reply.send(answer);
    }

    /// Answers the appearance editor, or reverts its preview once it is gone.
    async fn answer_editor(&mut self, request: Option<AppearanceRequest>) -> anyhow::Result<()> {
        match request {
            Some(request) => {
                self.answer_appearance_editor(request).await;
                Ok(())
            }
            None => self.release_appearance_editor().await,
        }
    }

    /// Answers the appearance editor; its failures go back to it instead of the status, as the
    /// palette's do. The inherited appearance is read again first, as for settings pickers.
    async fn answer_appearance_editor(&mut self, request: AppearanceRequest) {
        self.refresh_inherited().await;
        let owner = self.editor_owner;
        let result = match request.kind {
            AppearanceRequestKind::Refresh => self.read_shared_appearance().await,
            AppearanceRequestKind::Preview(appearance) => {
                self.change_shared_appearance(shared::Change::Preview {
                    appearance: Box::new(appearance),
                    owner,
                })
                .await
            }
            AppearanceRequestKind::Save(appearance) => {
                self.change_shared_appearance(shared::Change::Save {
                    appearance: Some(Box::new(appearance)),
                    owner,
                })
                .await
            }
            AppearanceRequestKind::Revert => {
                self.change_shared_appearance(shared::Change::Revert(owner))
                    .await
            }
            AppearanceRequestKind::TabTitle(mode) => self.client.set_tab_title_mode(mode).await,
        };
        let _ = request
            .reply
            .send(result.map_err(|error| format!("{error:#}")));
    }

    /// Stops answering a dropped appearance editor and reverts the preview it held.
    async fn release_appearance_editor(&mut self) -> anyhow::Result<()> {
        self.appearance = None;
        if self.desktop.state().preview_owner != Some(*self.editor_owner.as_ref()) {
            return Ok(());
        }
        self.change_shared_appearance(shared::Change::Revert(self.editor_owner))
            .await
    }

    async fn follow(
        &mut self,
        update: ServerUpdate,
        renderer: &ShellRenderer,
    ) -> anyhow::Result<()> {
        match update {
            ServerUpdate::Desktop(event) => self.apply(event, renderer).await,
            ServerUpdate::Activity(snapshot) => {
                let titles = DesktopEvent::session_titles(&snapshot);
                // Attention keeps its last known state while activity is unavailable.
                if let TerminalActivitySnapshot::Known(activities) = snapshot {
                    renderer.notify(ShellCommand::Activity(activities)).await;
                }
                self.apply(titles, renderer).await
            }
            ServerUpdate::Agents(snapshot) => {
                renderer.notify(ShellCommand::Agents(snapshot)).await;
                Ok(())
            }
            ServerUpdate::AgentThreads(history) => {
                renderer.notify(ShellCommand::AgentThreads(history)).await;
                Ok(())
            }
            ServerUpdate::Usage(snapshot) => {
                renderer.notify(ShellCommand::Usage(snapshot)).await;
                Ok(())
            }
            ServerUpdate::AppItems(feeds) => {
                renderer.notify(ShellCommand::AppItems(feeds)).await;
                Ok(())
            }
            ServerUpdate::AppNames(names) => {
                renderer.notify(ShellCommand::AppNames(names)).await;
                Ok(())
            }
            ServerUpdate::Branches(snapshot) => {
                renderer.notify(ShellCommand::Branches(snapshot)).await;
                Ok(())
            }
            ServerUpdate::CatalogChanged => {
                self.catalog_refresh.changed(tokio::time::Instant::now());
                Ok(())
            }
        }
    }

    /// Reads the catalog the server named as changed, which the next publishing shows; a failure is
    /// logged and read again.
    async fn follow_catalog(&mut self, renderer: &ShellRenderer) {
        if let Err(error) = self.read_catalog(renderer).await {
            self.catalog_refresh.log(&error);
        }
    }

    async fn read_catalog(&mut self, renderer: &ShellRenderer) -> anyhow::Result<()> {
        let read =
            refresh_desktop_catalog::execute((), &mut self.desktop, &self.client, &self.settings)
                .await;
        let stale = self
            .catalog_refresh
            .settle(&read, tokio::time::Instant::now());
        if let Some(stale) = stale {
            self.desktop.withdraw_error(&stale);
        }
        if read.is_ok() {
            renderer.notify(ShellCommand::CatalogRead).await;
        }
        read
    }

    /// Opens an agent's session as the palette opens a session outside the profile, here and
    /// now, or says it runs outside every project, which the quake window shows; the rest runs in
    /// the background, as [`agents::answer_off_loop`] does.
    async fn answer_agent_panel(
        &mut self,
        request: AgentRequest,
        renderer: &ShellRenderer,
        commands: &mpsc::Sender<ShellCommand>,
    ) {
        let Some((id, session)) = agents::answer_off_loop(&self.access, request, commands) else {
            return;
        };
        let result = open_available_desktop_session::execute(
            OpenDesktopSession::new(session),
            &mut self.desktop,
            &self.client,
            renderer,
        )
        .await;
        let outcome = match result {
            Ok(OpenedAvailableSession::InProfile) => AgentOutcome::Done,
            Ok(OpenedAvailableSession::OutsideEveryProject) => AgentOutcome::OutsideEveryProject,
            Err(error) => AgentOutcome::Failed(format!("{error:#}")),
        };
        renderer
            .notify(ShellCommand::Agent(AgentReply { id, outcome }))
            .await;
    }

    /// Reads what the profile selector lists beyond the catalog in the background, so the
    /// desktop keeps answering meanwhile, unless an earlier reading still runs.
    fn summarize_profiles(
        &self,
        running: &mut Option<JoinHandle<()>>,
        commands: &mpsc::Sender<ShellCommand>,
    ) {
        if running.as_ref().is_some_and(|task| !task.is_finished()) {
            return;
        }
        let access = self.access.clone();
        let profile_ids: Vec<ProfileId> = self
            .desktop
            .catalog()
            .profiles
            .iter()
            .map(Profile::id)
            .collect();
        let commands = commands.clone();
        *running = Some(tokio::spawn(async move {
            match client::profile_summaries(&access, &profile_ids).await {
                Ok(summaries) => {
                    let _ = commands
                        .send(ShellCommand::ProfileSummaries(summaries))
                        .await;
                }
                Err(error) => {
                    tracing::warn!(
                        error = format!("{error:#}"),
                        "the profiles were not summarized"
                    );
                }
            }
        }));
    }

    /// Edits profiles and projects for the window's card; its failure goes back to the card, and
    /// the window's catalog and profile summaries follow what changed.
    async fn answer_catalog_editor(
        &mut self,
        request: CatalogEditorRequest,
        window: &mut WindowRequests,
        renderer: &ShellRenderer,
    ) -> anyhow::Result<()> {
        let answer = catalog_editor::answer(&self.client, request).await;
        window.catalog_editor_reply = Some(answer.reply);
        if !answer.catalog_changed {
            return Ok(());
        }
        let read = self.read_catalog(renderer).await;
        self.summarize_profiles(&mut window.summarizing, &window.commands);
        match read {
            // The window already says it lost the server.
            Err(error) if !self.desktop.connected() => self.catalog_refresh.log(&error),
            Err(error) => {
                self.catalog_refresh.report(&error);
                return Err(error);
            }
            Ok(()) => {}
        }
        Ok(())
    }

    async fn select_profile(&mut self, profile: RequestedProfile) -> anyhow::Result<()> {
        let profile_id = match profile {
            RequestedProfile::Id(profile_id) => profile_id,
            RequestedProfile::NameOrId(requested) => {
                select_desktop_profile::execute(
                    SelectDesktopProfile {
                        requested: Some(requested),
                        remembered: None,
                    },
                    &self.client,
                )
                .await?
            }
        };
        change_desktop_profile::execute(profile_id, &mut self.desktop, &self.client, &self.settings)
            .await
    }

    /// Runs a palette request; its failure goes back to the palette instead of the status.
    async fn answer_palette(
        &mut self,
        request: PaletteRequest,
        renderer: &ShellRenderer,
    ) -> PaletteReply {
        let done = |result: anyhow::Result<()>| result.map(|()| PaletteOutcome::Done);
        let outcome = match request.kind {
            PaletteRequestKind::Open(session) => done(
                open_desktop_session::execute(
                    OpenDesktopSession::new(session),
                    &mut self.desktop,
                    &self.client,
                    renderer,
                )
                .await,
            ),
            PaletteRequestKind::OpenAvailable(session) => done(opened_in_profile(
                open_available_desktop_session::execute(
                    OpenDesktopSession::new(session),
                    &mut self.desktop,
                    &self.client,
                    renderer,
                )
                .await,
            )),
            PaletteRequestKind::Kill(session) => done(self.kill(session, renderer).await),
            PaletteRequestKind::LoadProfileProjects(profile_id) => self
                .client
                .profile_projects(profile_id)
                .await
                .map(PaletteOutcome::ProfileProjects),
            PaletteRequestKind::SaveProfileProjects(update) => {
                match self.client.update_profile_projects(&update).await {
                    // The sessions follow the new members.
                    Ok(()) => done(
                        execute_desktop_action::execute(
                            ExecuteDesktopAction::Refresh,
                            &mut self.desktop,
                            &mut self.client,
                            renderer,
                            &self.settings,
                        )
                        .await
                        .context("saved the projects, but the sessions did not refresh"),
                    ),
                    Err(error) => Err(error),
                }
            }
        };
        PaletteReply {
            id: request.id,
            outcome: outcome.unwrap_or_else(|error| PaletteOutcome::Failed(format!("{error:#}"))),
        }
    }

    /// Saves a drop on the tab row, which the window already shows; when the save fails, the
    /// tabs return to the server's order and the window says why at its tab row's end.
    async fn move_tabs(
        &mut self,
        drop: MoveDesktopTabs,
        renderer: &ShellRenderer,
    ) -> anyhow::Result<()> {
        let moved =
            move_desktop_tabs::execute(drop, &mut self.desktop, &self.client, renderer).await;
        if let Err(error) = &moved {
            renderer
                .notify(ShellCommand::MoveFailed(format!("{error:#}")))
                .await;
        }
        moved
    }

    /// Starts a session outside every project on this machine, or on `host`, in `folder` there,
    /// and has the window ask the quake window to show it, since the session window keeps no such
    /// sessions.
    async fn start_shell_for_quake(
        &self,
        host: Option<&RemoteHost>,
        folder: &ScratchFolder,
        renderer: &ShellRenderer,
    ) -> anyhow::Result<()> {
        let base = ScratchSessionBase::try_new(SessionName::try_new(
            crate::quake::SCRATCH_SESSION_BASE.to_owned(),
        )?)?;
        let session = self
            .client
            .start_scratch_session(&base, host, folder)
            .await
            .context("starting a shell for the quake window")?;
        renderer.notify(ShellCommand::OpenInQuake(session)).await;
        Ok(())
    }

    /// Ends a profile session on its machine, as the palette and a tab's menu ask.
    async fn kill(&mut self, session: HostSession, renderer: &ShellRenderer) -> anyhow::Result<()> {
        kill_desktop_session::execute(session, &mut self.desktop, &self.client, renderer).await
    }

    fn report(&mut self, result: anyhow::Result<()>) {
        if let Err(error) = result {
            self.desktop.report_error(&error);
        }
    }
}

/// What the window, settings pickers, and the appearance editor last learned of the desktop.
#[derive(Default)]
struct Published {
    status: PublishedOnce<DesktopStatus>,
    catalog: PublishedOnce<TerminalCatalog>,
    host_wakes: PublishedOnce<Vec<crate::window_shell::host_wake::HostWake>>,
    state: Option<State>,
}

impl Published {
    /// Whether the published state shows a preview; once published, the desktop's state is it.
    fn previewing(&self) -> bool {
        self.state
            .as_ref()
            .is_some_and(|state| state.preview_owner.is_some())
    }
}

/// What the desktop waits on: the window's events, `None` once it dropped their sender, the
/// server's updates, when the catalog should be read again, settings pickers' requests, the
/// appearance editor's requests, `None` once it is dropped, the time to read the shared appearance
/// again, and a session the task picker started, whose tab opens.
enum Input {
    Window(Option<ShellEvent>),
    Server(ServerUpdate),
    CatalogRefresh,
    Request(DesktopRequest),
    Editor(Option<AppearanceRequest>),
    SharedAppearanceChanged,
    PreviewLiveness,
    /// A wake waits for its host, so the server should try the hosts again.
    WakeCheck,
    TaskSession(StartedTaskSession),
}

/// The window's events, the server's updates, sessions the task picker started, and when to read
/// the shared appearance again.
struct InputSources {
    events: mpsc::UnboundedReceiver<ShellEvent>,
    follower: ServerFollower,
    task_sessions: mpsc::Receiver<StartedTaskSession>,
    shared_appearance: SharedAppearanceWatch,
    preview_liveness: tokio::time::Interval,
    wake_checks: tokio::time::Interval,
}

impl InputSources {
    /// Stops taking input but keeps the follower, which then stops in turn.
    fn into_follower(self) -> ServerFollower {
        self.follower
    }
}

/// What the desktop keeps between the window's events, and where work it answers off its loop
/// reports.
struct WindowRequests {
    /// The session the window shows, which the server counts as viewed.
    viewed: Option<HostSession>,
    /// Reads what the profile selector lists beyond the catalog.
    summarizing: Option<JoinHandle<()>>,
    /// The palette's answer, which the window takes after the catalog its request changed.
    palette_reply: Option<PaletteReply>,
    /// The card's answer, which the window takes after the catalog its request changed.
    catalog_editor_reply: Option<CatalogEditorReply>,
    /// Reaches the window from work the desktop answers off its loop.
    commands: mpsc::Sender<ShellCommand>,
    /// Hands the loop a session the task picker started, whose tab it opens.
    task_sessions: mpsc::Sender<StartedTaskSession>,
    /// Drafts the task picker's New task row's task.
    task_drafts: TaskDrafts,
}

/// Whether a palette's or the task picker's session opened in the profile; the catalogs they list
/// hold only sessions of active projects.
fn opened_in_profile(opened: anyhow::Result<OpenedAvailableSession>) -> anyhow::Result<()> {
    match opened? {
        OpenedAvailableSession::InProfile => Ok(()),
        OpenedAvailableSession::OutsideEveryProject => {
            anyhow::bail!("session belongs to no active project")
        }
    }
}

/// Follows the selected profile's saved tabs, the activity of the sessions the window shows,
/// every agent with the thread history, for the Agents panel, and changes of the catalog.
fn follow(
    access: &ServerAccess,
    subscription: watch::Receiver<DesktopSubscription>,
    activity: watch::Receiver<TerminalActivitySubscriptions>,
    catalog: HeldCatalog,
) -> ServerFollower {
    ServerFollower::spawn(
        access.clone(),
        Interests {
            subscription: Some(subscription),
            activity,
            agents: AgentsInterest::AgentsAndThreads,
            usage: true,
            app_items: true,
            branches: true,
            catalog: Some(catalog),
        },
    )
}

/// The next settings picker's request; never, when the window serves none.
async fn next_request(requests: &mut Option<DesktopRequests>) -> Option<DesktopRequest> {
    match requests {
        Some(requests) => requests.next().await,
        None => std::future::pending().await,
    }
}

/// The appearance editor's next request, `None` once it is gone; never, without an editor.
async fn next_editor_request(
    appearance: &mut Option<AppearanceRequests>,
) -> Option<AppearanceRequest> {
    match appearance {
        Some(appearance) => appearance.next().await,
        None => std::future::pending().await,
    }
}

async fn read_inherited_appearance(
    read: fn() -> InheritedAppearance,
) -> anyhow::Result<InheritedAppearance> {
    tokio::task::spawn_blocking(read)
        .await
        .context("reading the appearance of the Ghostty configuration")
}

/// Decides which results of a retried operation to log: a failure that repeats on every retry,
/// such as each preview liveness tick, is logged once, and so is the first success after it.
#[derive(Debug, Default)]
struct FailureLog {
    logged: Option<String>,
}

#[derive(Debug, Eq, PartialEq)]
enum FailureLogEntry {
    Failed(String),
    Recovered,
}

impl FailureLog {
    fn record(&mut self, result: anyhow::Result<()>) -> Option<FailureLogEntry> {
        match result {
            Ok(()) => self.logged.take().map(|_| FailureLogEntry::Recovered),
            Err(error) => {
                let error = format!("{error:#}");
                if self.logged.as_ref() == Some(&error) {
                    return None;
                }
                self.logged = Some(error.clone());
                Some(FailureLogEntry::Failed(error))
            }
        }
    }
}

fn preview_liveness_timer() -> tokio::time::Interval {
    let mut timer = tokio::time::interval(PREVIEW_LIVENESS_INTERVAL);
    timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    timer
}

/// The window header's view of the desktop's state.
fn desktop_status(state: &State) -> DesktopStatus {
    DesktopStatus {
        profiles: state
            .catalog
            .profiles
            .iter()
            .filter_map(|profile| {
                Some(ProfileChoice {
                    id: ProfileId::try_new(profile.id).ok()?,
                    name: profile.name.clone(),
                })
            })
            .collect(),
        profile_id: ProfileId::try_new(state.profile).ok(),
        connected: state.connected,
        message: state.message.clone(),
        activity: String::new(),
        offline_hosts: state
            .offline_hosts
            .iter()
            .filter_map(|offline| RemoteHost::try_new(offline.host.clone()).ok())
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use mimux_wire::ghostty::{Catalog, OfflineHost, ProfileEntry};

    use super::*;
    use crate::test_fixtures::{desktop_state, host};

    #[test]
    fn a_repeated_failure_is_logged_once_until_it_changes_or_ends() {
        let mut log = FailureLog::default();
        let unreadable = || Err(anyhow::anyhow!("desktop.json is unreadable"));

        assert_eq!(log.record(Ok(())), None);
        assert_eq!(
            log.record(unreadable()),
            Some(FailureLogEntry::Failed(
                "desktop.json is unreadable".to_owned()
            ))
        );
        assert_eq!(log.record(unreadable()), None);
        assert_eq!(
            log.record(Err(anyhow::anyhow!("the lock is held"))),
            Some(FailureLogEntry::Failed("the lock is held".to_owned()))
        );
        assert_eq!(log.record(Ok(())), Some(FailureLogEntry::Recovered));
        assert_eq!(log.record(Ok(())), None);
        assert_eq!(
            log.record(unreadable()),
            Some(FailureLogEntry::Failed(
                "desktop.json is unreadable".to_owned()
            ))
        );
    }

    #[test]
    fn status_names_the_selected_profile_and_offline_hosts() {
        let profile = |id: i64, name: &str| ProfileEntry {
            id,
            name: name.to_owned(),
            color: String::new(),
        };
        let state = State {
            profile: 2,
            catalog: Catalog {
                profiles: vec![profile(1, "Work"), profile(2, "Phone")],
                sessions: Vec::new(),
            },
            offline_hosts: vec![OfflineHost {
                host: "notebook".to_owned(),
                reason: "host unreachable".to_owned(),
            }],
            ..desktop_state("Synced")
        };

        let status = desktop_status(&state);

        assert_eq!(status.profiles.len(), 2);
        assert_eq!(status.profile_name(), Some("Phone"));
        assert!(status.connected);
        assert_eq!(status.message, "Synced");
        assert_eq!(status.offline_hosts, [host("notebook")]);
    }
}
