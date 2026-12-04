//! The quake task: keeps the quake window's own sessions, grouped by machine and independent of
//! every profile's saved tabs, and drives its window shell through [`ShellCommand`]s as the
//! desktop task drives the session window.
//!
//! The quake remembers its sessions, the one it showed last, and the scratch session it started
//! for each startup project in `gui/<port>/quake.json`. At launch it opens a scratch session on
//! this machine for each startup project Mimux's configuration lists, the one it started for the
//! project while it runs and otherwise a new one in the project's folder, then restores the
//! sessions still running, and starts a scratch session on this machine when it holds none. A
//! session leaves the quake when the user closes or kills it, or once its machine no longer runs
//! it; a terminal that stops while its session still runs leaves its tab to say why.
//! The session picker lists the catalog of the quake's own profile choice, which starts from the
//! session window's remembered profile and then the server's active one, and opening a session
//! there saves no profile tab.

pub mod attention;
pub mod desk_presence;
pub mod dock;
pub mod dock_bus;
pub mod list;
pub mod project_hosts;
pub mod server_wait;
pub mod sessions;
mod settings;
mod startup;

use std::{collections::HashMap, path::PathBuf, time::Instant};

use anyhow::Context as _;
use mimux_application::ghostty::{
    DesktopEvent,
    ports::{
        DesktopClient as _, DesktopRenderer as _, DesktopSettings as _, NativeSessionTab,
        NativeTabCloseReason, NativeTabProject, NativeTabUpdate,
    },
    quake_sessions,
    read_available_catalog::{self, AvailableCatalog},
    require_persistent_sessions,
    select_desktop_profile::{self, SelectDesktopProfile},
    session_tab_title,
    start_catalog_session::{self, CatalogMembership, StartCatalogSession, StartedCatalogSession},
};
use mimux_models::{
    HostSession, ProfileId, ProjectId, RemoteHost, RemoteHostListing, ScratchSessionBase,
    SessionName, TerminalTabTitleMode,
    connections::ConfiguredServerPort,
    terminal_activity::{TerminalActivitySnapshot, TerminalActivitySubscriptions, TerminalTitle},
    terminal_catalog::TerminalCatalog,
};
use tokio::sync::{mpsc, watch};

use self::{
    sessions::QuakeSessions,
    settings::{QuakeSettings, QuakeSettingsFile},
    startup::{StartupReport, StartupScratchSessions, startup_sessions},
};
use crate::{
    controller::{
        PublishedOnce, ServerConnection, ServerFollower, close_pickers, focus_session,
        replace_if_changed, session_tab_key,
    },
    desktop::{
        agents, catalog_editor,
        catalog_refresh::CatalogRefresh,
        client::RpcDesktopClient,
        host_wakes::{self, DesktopHostWakes},
        renderer::ShellRenderer,
        server_updates::{AgentsInterest, HeldCatalog, Interests, ServerUpdate},
        settings::DesktopSettingsFile,
        uploads,
    },
    server_access::ServerAccess,
    window_shell::{
        DesktopStatus, LaunchTabs, ProfileChoice, RequestedProfile, ScratchFolder, ShellCommand,
        ShellEvent,
        agents::AgentRequest,
        catalog_editor::{CatalogEditorReply, CatalogEditorRequest},
        palette::{PaletteOutcome, PaletteReply, PaletteRequest, PaletteRequestKind},
    },
};

/// The quake names its scratch sessions `quake`, then `quake-1`, `quake-2`, and so on, as the
/// session window names the shells it starts for the quake to show.
pub(crate) const SCRATCH_SESSION_BASE: &str = "quake";

/// What the quake needs from the composition root.
pub struct QuakeOptions {
    pub access: ServerAccess,
    /// The window's client, which its appearance editor shares.
    pub client: RpcDesktopClient,
    pub port: ConfiguredServerPort,
    /// Mimux's configuration file; the quake keeps its state beside it under `gui/<port>/`.
    pub configuration: PathBuf,
}

/// A connected quake with its restored sessions, ready to drive its window.
pub struct QuakeTask {
    access: ServerAccess,
    client: RpcDesktopClient,
    settings: QuakeSettingsFile,
    base: ScratchSessionBase,
    profile_id: ProfileId,
    catalog: TerminalCatalog,
    /// When the first reading of the catalog began.
    catalog_read_at: Instant,
    catalog_refresh: CatalogRefresh,
    sessions: QuakeSessions,
    /// The session the quake showed last, which it shows again at launch.
    shown: Option<HostSession>,
    /// The scratch session the quake started on this machine for each startup project.
    startup_scratch: StartupScratchSessions,
    local_sessions: Vec<SessionName>,
    /// The shared tab title setting, which shapes each tab's title with its program's, and which
    /// the window's appearance editor follows from here.
    tab_title_mode: watch::Sender<TerminalTabTitleMode>,
    /// The program titles the server last reported for the quake's sessions.
    session_titles: HashMap<HostSession, TerminalTitle>,
    connection: ServerConnection,
    host_wakes: DesktopHostWakes,
    /// Why configured startup projects did not open, until [`Self::run`] logs it.
    startup_report: StartupReport,
}

impl QuakeTask {
    /// Connects, checks the terminal lifecycle, reads the catalog, opens a scratch session for each
    /// configured startup project, and keeps the saved sessions that still run.
    pub async fn start(options: QuakeOptions) -> anyhow::Result<Self> {
        let QuakeOptions {
            access,
            client,
            port,
            configuration,
        } = options;
        require_persistent_sessions::execute((), &client).await?;
        let base =
            ScratchSessionBase::try_new(SessionName::try_new(SCRATCH_SESSION_BASE.to_owned())?)?;
        let settings = QuakeSettingsFile::new(&configuration, port);
        let saved = settings.load()?;
        // Until the quake picks a profile of its own, it lists the session window's first.
        let remembered = saved.profile.map(|profile| *profile.as_ref()).or_else(|| {
            DesktopSettingsFile::new(&configuration, port)
                .load()
                .ok()
                .and_then(|desktop| desktop.profile)
        });
        let profile_id = select_desktop_profile::execute(
            SelectDesktopProfile {
                requested: None,
                remembered,
            },
            &client,
        )
        .await?;
        let catalog_read_at = Instant::now();
        let mut catalog = client.catalog(profile_id).await?;
        let mut local_sessions = client.local_sessions().await?;
        let startup = startup_sessions(
            &client,
            &configuration,
            &local_sessions,
            &base,
            &saved.startup_scratch,
            |startup_scratch| {
                settings.save(&QuakeSettings {
                    startup_scratch: startup_scratch.clone(),
                    ..saved.clone()
                })
            },
        )
        .await;
        if startup.started {
            // Starting sessions changed what this machine runs and what the catalog shows live.
            catalog = client.catalog(profile_id).await?;
            local_sessions = client.local_sessions().await?;
        }
        let restored = saved.sessions.into_iter().filter(|session| {
            quake_sessions::still_runs(session, &local_sessions, &catalog.remote_hosts)
        });
        let sessions = QuakeSessions::from_saved(
            startup.sessions.iter().cloned().chain(restored),
            &configured_hosts(&catalog),
        );
        let shown = saved
            .shown
            .filter(|session| sessions.contains(session))
            .or_else(|| startup.sessions.first().cloned());
        let task = Self {
            access,
            client,
            settings,
            base,
            profile_id,
            catalog,
            catalog_read_at,
            catalog_refresh: CatalogRefresh::default(),
            sessions,
            shown,
            startup_scratch: startup.scratch,
            local_sessions,
            tab_title_mode: watch::Sender::new(TerminalTabTitleMode::default()),
            session_titles: HashMap::new(),
            connection: ServerConnection::new(startup.report.notice()),
            host_wakes: DesktopHostWakes::default(),
            startup_report: startup.report,
        };
        task.save()?;
        Ok(task)
    }

    /// The shared tab title setting as the quake follows it.
    #[must_use]
    pub fn tab_title_modes(&self) -> watch::Receiver<TerminalTabTitleMode> {
        self.tab_title_mode.subscribe()
    }

    /// The quake's sessions as the tabs its window opens at launch, before it shows, with the
    /// session it shows, so their terminals attach while the window builds; [`Self::run`] then
    /// finds them open. A quake holding no session opens none, and [`Self::run`] starts one.
    #[must_use]
    pub fn launch_tabs(&self) -> LaunchTabs {
        LaunchTabs {
            tabs: self
                .sessions
                .as_slice()
                .iter()
                .map(|session| self.session_tab(session))
                .collect(),
            shown: self.shown_at_launch().cloned(),
        }
    }

    /// The session the quake shows at launch: the one it showed last, else its first.
    fn shown_at_launch(&self) -> Option<&HostSession> {
        self.shown
            .as_ref()
            .or_else(|| self.sessions.as_slice().first())
    }

    /// Runs until the window reports [`ShellEvent::WindowClosing`] or drops its event sender,
    /// leaving every session running. `commands` reaches the window shell on the GTK main thread.
    pub async fn run(
        mut self,
        commands: mpsc::Sender<ShellCommand>,
        mut events: mpsc::UnboundedReceiver<ShellEvent>,
    ) -> anyhow::Result<()> {
        // The window sends its output to its log only after the quake started.
        std::mem::take(&mut self.startup_report).log();
        let window_commands = commands.clone();
        let renderer = ShellRenderer::new(commands);
        let mut viewed: Option<HostSession> = None;
        let (activity, activity_interest) = watch::channel(self.activity_subscriptions(None));
        let mut follower = ServerFollower::spawn(
            self.access.clone(),
            Interests {
                subscription: None,
                activity: activity_interest,
                agents: AgentsInterest::AgentsAndThreads,
                usage: false,
                app_items: true,
                branches: false,
                catalog: Some(HeldCatalog::ReadAt(self.catalog_read_at)),
            },
        );
        let restored = self.restore(&renderer).await;
        self.report(restored);
        let mut status = PublishedOnce::default();
        let mut catalog = PublishedOnce::default();
        let mut outside = PublishedOnce::default();
        let mut published_wakes = PublishedOnce::default();
        let mut wake_checks = host_wakes::wake_check_timer();
        let mut reply: Option<PaletteReply> = None;
        let mut catalog_editor_reply = None;
        loop {
            self.host_wakes
                .follow(&self.catalog.remote_hosts, host_wakes::wake_now());
            status
                .notify(&renderer, &self.status(), ShellCommand::Status)
                .await;
            catalog
                .notify(&renderer, &self.catalog, ShellCommand::Catalog)
                .await;
            published_wakes
                .notify(&renderer, self.host_wakes.wakes(), ShellCommand::HostWakes)
                .await;
            outside
                .notify(
                    &renderer,
                    &self.sessions_outside_projects(),
                    ShellCommand::SessionsOutsideProjects,
                )
                .await;
            // After the catalog, so the palette lists what its request changed.
            if let Some(reply) = reply.take() {
                renderer.notify(ShellCommand::Palette(reply)).await;
            }
            if let Some(reply) = catalog_editor_reply.take() {
                renderer.notify(ShellCommand::CatalogEditor(reply)).await;
            }
            let waking = self.host_wakes.waiting();
            let input = tokio::select! {
                event = events.recv() => Input::Window(event),
                Some(update) = follower.next() => Input::Server(update),
                () = self.connection.retry_due() => Input::RetryReconnect,
                () = self.catalog_refresh.due() => Input::CatalogRefresh,
                _ = wake_checks.tick(), if waking => Input::WakeCheck,
            };
            if let Input::Window(Some(event)) = &input {
                self.connection.clear_failure_for(event);
            }
            let result = match input {
                Input::Window(None | Some(ShellEvent::WindowClosing)) => break,
                Input::Window(Some(ShellEvent::Viewed(session))) => {
                    viewed = session;
                    self.remember_shown(viewed.as_ref())
                }
                Input::Window(Some(ShellEvent::Palette(request))) => {
                    reply = Some(self.answer_palette(request, &renderer).await);
                    Ok(())
                }
                Input::Window(Some(ShellEvent::CatalogEditor(request))) => {
                    self.answer_catalog_editor(request, &mut catalog_editor_reply, &renderer)
                        .await
                }
                Input::Window(Some(ShellEvent::Upload(request))) => {
                    uploads::answer(&self.access, request, &window_commands);
                    Ok(())
                }
                Input::Window(Some(ShellEvent::Agent(request))) => {
                    self.answer_agent(request, &window_commands);
                    Ok(())
                }
                Input::Window(Some(event)) => self.answer_window(event, &renderer).await,
                Input::Server(update) => self.follow(update, &renderer).await,
                Input::RetryReconnect => self.retry_reconnect(&renderer).await,
                Input::WakeCheck => self.host_wakes.check(&self.client, &renderer).await,
                Input::CatalogRefresh => {
                    self.follow_catalog(&renderer).await;
                    Ok(())
                }
            };
            self.report(result);
            replace_if_changed(&activity, self.activity_subscriptions(viewed.as_ref()));
        }
        follower.stop().await;
        Ok(())
    }

    /// Does what the window asks of the quake's sessions and profile.
    async fn answer_window(
        &mut self,
        event: ShellEvent,
        renderer: &ShellRenderer,
    ) -> anyhow::Result<()> {
        match event {
            ShellEvent::Closed {
                session, reason, ..
            } => self.closed(session, reason, renderer).await,
            ShellEvent::NewTab => self.show_picker(renderer).await,
            ShellEvent::Open(open) => {
                self.open(open.session, open.insert_after.as_ref(), renderer)
                    .await
            }
            ShellEvent::StartScratch {
                host,
                insert_after,
                folder,
            } => {
                self.start_scratch(host.as_ref(), insert_after.as_ref(), &folder, renderer)
                    .await
            }
            ShellEvent::StartProjectShell {
                project,
                host,
                insert_after,
            } => {
                self.start_project_shell(&project, host.as_ref(), insert_after.as_ref(), renderer)
                    .await
            }
            ShellEvent::OpenProjectSession { project, host } => {
                self.open_project_session(&project, host.as_ref(), renderer)
                    .await
            }
            ShellEvent::Kill(session) => self.kill(&session, renderer).await,
            ShellEvent::RefreshSessions => self.refresh_sessions(renderer).await,
            ShellEvent::TryRemoteHosts => self.client.refresh_remote_hosts().await,
            ShellEvent::WakeHost(host) => {
                self.host_wakes.wake(host, &self.client, renderer).await;
                Ok(())
            }
            ShellEvent::SelectProfile(profile) => self.select_profile(profile).await,
            // The quake shows no profile selector or task picker and is not summoned; the run loop
            // answers the rest.
            ShellEvent::SummarizeProfiles
            | ShellEvent::Summon(_)
            | ShellEvent::Agent(_)
            | ShellEvent::MoveTabs(_)
            | ShellEvent::Palette(_)
            | ShellEvent::CatalogEditor(_)
            | ShellEvent::Upload(_)
            | ShellEvent::TaskPicker(_)
            | ShellEvent::Viewed(_)
            | ShellEvent::BranchesOpened
            | ShellEvent::WindowClosing => Ok(()),
        }
    }

    /// Answers the inbox's requests in the background, as the session window's Agents panel's
    /// are. The window opens agents' sessions among the quake's own, so it asks the quake to open
    /// none.
    fn answer_agent(&self, request: AgentRequest, commands: &mpsc::Sender<ShellCommand>) {
        if let Some((_, session)) = agents::answer_off_loop(&self.access, request, commands) {
            tracing::warn!(%session, "ignored opening a session the quake opens itself");
        }
    }

    /// Shows the startup and restored sessions, starting a scratch session on this machine when
    /// the quake holds none, and shows the session to show at launch, else the first, or the
    /// quake's own list, in place of the startup picker. A local shell the window shows, as one
    /// opened before the server answered, stays shown.
    async fn restore(&mut self, renderer: &ShellRenderer) -> anyhow::Result<()> {
        let started = if self.sessions.as_slice().is_empty() {
            self.start_scratch_session(None, None, &ScratchFolder::Home)
                .await
                .map(|_| ())
        } else {
            Ok(())
        };
        let local_shell_shown = renderer.shows_local_shell().await?;
        self.reconcile(renderer).await?;
        if !local_shell_shown && let Some(session) = self.shown_at_launch() {
            focus_session(renderer, session).await?;
        }
        close_pickers(renderer).await?;
        started
    }

    /// A user's close forgets the session; a stopped terminal leaves its tab, showing why, while
    /// the session's machine still runs it, and the session leaves once it ended.
    async fn closed(
        &mut self,
        session: HostSession,
        reason: NativeTabCloseReason,
        renderer: &ShellRenderer,
    ) -> anyhow::Result<()> {
        match reason {
            NativeTabCloseReason::Controller => return Ok(()),
            NativeTabCloseReason::User => {
                if self.sessions.remove(&session) {
                    self.save()?;
                }
            }
            NativeTabCloseReason::Detached => self.sessions.mark_stopped(&session),
        }
        self.refresh_local_sessions().await?;
        self.forget_ended()?;
        self.reconcile(renderer).await
    }

    /// Forgets the stopped sessions their machine no longer runs: they ended rather than
    /// detached. A host whose latest listing is pending or failed keeps them.
    fn forget_ended(&mut self) -> anyhow::Result<()> {
        let (local_sessions, remote_hosts) = (&self.local_sessions, &self.catalog.remote_hosts);
        if self.sessions.forget_ended(|session| {
            quake_sessions::still_runs(session, local_sessions, remote_hosts)
        }) {
            self.save()?;
        }
        Ok(())
    }

    async fn show_picker(&mut self, renderer: &ShellRenderer) -> anyhow::Result<()> {
        self.refresh_sessions(renderer).await?;
        let tabs = renderer.tabs().await?;
        match tabs.iter().find(|tab| tab.session.is_none()) {
            Some(picker) => renderer.focus_tab(picker.id).await,
            None => renderer.create_picker_tab().await,
        }
    }

    /// Reads every machine's sessions again, so the list and the picker offer what runs now. A
    /// host that does not answer keeps its last listing.
    async fn refresh_sessions(&mut self, renderer: &ShellRenderer) -> anyhow::Result<()> {
        if let Err(error) = self.client.refresh_remote_hosts().await {
            self.report(Err(error));
        }
        self.refresh_catalog().await?;
        self.refresh_local_sessions().await?;
        self.forget_ended()?;
        self.reconcile(renderer).await
    }

    /// Shows `session` in the quake, adding it first right after `insert_after` or else after its
    /// machine's last session, and closes the picker. A stopped session's tab gives way to a
    /// fresh one, which attaches it again.
    async fn open(
        &mut self,
        session: HostSession,
        insert_after: Option<&HostSession>,
        renderer: &ShellRenderer,
    ) -> anyhow::Result<()> {
        if self.sessions.unmark_stopped(&session) {
            let shown = renderer.tabs().await?;
            if let Some(tab) = shown
                .iter()
                .find(|tab| tab.session.as_ref() == Some(&session))
            {
                renderer.close_tab(tab.id).await?;
            }
        }
        if self.sessions.add(
            session.clone(),
            insert_after,
            &configured_hosts(&self.catalog),
        )? {
            self.save()?;
        }
        self.reconcile(renderer).await?;
        focus_session(renderer, &session).await?;
        close_pickers(renderer).await
    }

    async fn start_scratch(
        &mut self,
        host: Option<&RemoteHost>,
        insert_after: Option<&HostSession>,
        folder: &ScratchFolder,
        renderer: &ShellRenderer,
    ) -> anyhow::Result<()> {
        let session = self
            .start_scratch_session(host, insert_after, folder)
            .await?;
        self.open(session, insert_after, renderer).await?;
        self.refresh_local_sessions().await
    }

    /// Starts a scratch session in `folder` and adds it to the quake right after `insert_after`,
    /// or else after its machine's last session, saved but not yet shown.
    async fn start_scratch_session(
        &mut self,
        host: Option<&RemoteHost>,
        insert_after: Option<&HostSession>,
        folder: &ScratchFolder,
    ) -> anyhow::Result<HostSession> {
        self.sessions.ensure_room()?;
        let session = self
            .client
            .start_scratch_session(&self.base, host, folder)
            .await
            .with_context(|| match (host, folder) {
                (Some(host), ScratchFolder::Chosen(directory)) => {
                    format!("starting a session in {directory} on {host}")
                }
                (Some(host), _) => format!("starting a session on {host}"),
                (None, ScratchFolder::Chosen(directory)) => {
                    format!("starting a session in {directory}")
                }
                (None, _) => "starting a session on this machine".to_owned(),
            })?;
        // A new session took a name whose remembered startup session ended.
        if session.host().is_none() {
            self.startup_scratch.forget_session(session.name());
        }
        self.sessions.add(
            session.clone(),
            insert_after,
            &configured_hosts(&self.catalog),
        )?;
        self.save()?;
        Ok(session)
    }

    /// Starts the project's next free numbered session on this machine or `host`, in the
    /// project's folder there, and shows it right after `insert_after`, or else after its
    /// machine's last session.
    async fn start_project_shell(
        &mut self,
        project_id: &ProjectId,
        host: Option<&RemoteHost>,
        insert_after: Option<&HostSession>,
        renderer: &ShellRenderer,
    ) -> anyhow::Result<()> {
        let projects = self.client.projects().await?;
        let project = quake_sessions::active_project(&projects, project_id, "start")?;
        let running = match host {
            None => self.client.local_sessions().await?,
            Some(host) => match quake_sessions::host_listing(&self.catalog.remote_hosts, host) {
                Some(RemoteHostListing::Running(names)) => names.clone(),
                Some(RemoteHostListing::Pending | RemoteHostListing::Unreachable { .. }) | None => {
                    anyhow::bail!("{host} is not answering")
                }
            },
        };
        let name = quake_sessions::next_project_shell(project, &projects, &running)
            .with_context(|| format!("{} has no free session name", project.display_name()))?;
        let session = session_on(host, name);
        self.sessions.ensure_room_for(&session)?;
        self.client
            .ensure_session(&session)
            .await
            .with_context(|| format!("starting {session}"))?;
        self.refresh_catalog().await?;
        self.open(session, insert_after, renderer).await?;
        self.refresh_local_sessions().await
    }

    /// Shows the project's own session on this machine or `host` in a new tab after its
    /// machine's last: attached when the machine's latest listing shows it running, else started
    /// in the project's folder there.
    async fn open_project_session(
        &mut self,
        project_id: &ProjectId,
        host: Option<&RemoteHost>,
        renderer: &ShellRenderer,
    ) -> anyhow::Result<()> {
        let projects = self.client.projects().await?;
        let project = quake_sessions::active_project(&projects, project_id, "open")?;
        let name = SessionName::from(project.mux_session_name().clone());
        let running = match host {
            None => self.client.local_sessions().await?.contains(&name),
            Some(host) => quake_sessions::host_listing(&self.catalog.remote_hosts, host)
                .is_some_and(|listing| listing.runs(&name)),
        };
        let session = session_on(host, name);
        self.sessions.ensure_room_for(&session)?;
        if !running {
            self.client
                .ensure_session(&session)
                .await
                .with_context(|| format!("starting {session}"))?;
            self.refresh_catalog().await?;
        }
        self.open(session, None, renderer).await?;
        self.refresh_local_sessions().await
    }

    /// Reads the profile's catalog before switching, so a profile that no longer exists changes
    /// nothing.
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
        let catalog = self.client.catalog(profile_id).await?;
        self.use_profile(profile_id)?;
        self.catalog = catalog;
        Ok(())
    }

    /// Runs a palette request; its failure goes back to the palette instead of the status.
    async fn answer_palette(
        &mut self,
        request: PaletteRequest,
        renderer: &ShellRenderer,
    ) -> PaletteReply {
        let done = |result: anyhow::Result<()>| result.map(|()| PaletteOutcome::Done);
        let outcome = match request.kind {
            // Opening adds no project to the profile, since the quake saves no profile tab.
            PaletteRequestKind::Open(session) | PaletteRequestKind::OpenAvailable(session) => {
                done(self.attach_or_start(session, renderer).await)
            }
            PaletteRequestKind::Kill(session) => done(self.kill(&session, renderer).await),
            PaletteRequestKind::LoadProfileProjects(profile_id) => self
                .client
                .profile_projects(profile_id)
                .await
                .map(PaletteOutcome::ProfileProjects),
            PaletteRequestKind::SaveProfileProjects(update) => {
                match self.client.update_profile_projects(&update).await {
                    Ok(()) => done(
                        self.refresh_catalog()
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

    /// Edits profiles and projects for the window's card; its failure goes back to the card, and
    /// the quake's catalog follows what changed.
    async fn answer_catalog_editor(
        &mut self,
        request: CatalogEditorRequest,
        reply: &mut Option<CatalogEditorReply>,
        renderer: &ShellRenderer,
    ) -> anyhow::Result<()> {
        let answer = catalog_editor::answer(&self.client, request).await;
        *reply = Some(answer.reply);
        if !answer.catalog_changed {
            return Ok(());
        }
        match self.read_catalog(renderer).await {
            // The window already says it lost the server.
            Err(error) if !self.connection.connected() => self.catalog_refresh.log(&error),
            Err(error) => {
                self.catalog_refresh.report(&error);
                return Err(error);
            }
            Ok(()) => {}
        }
        Ok(())
    }

    /// Opens a catalog session, starting it in its project first when its machine does not run
    /// it; a remote one starts only once its host's latest listing shows it missing.
    async fn attach_or_start(
        &mut self,
        session: HostSession,
        renderer: &ShellRenderer,
    ) -> anyhow::Result<()> {
        self.sessions.ensure_room_for(&session)?;
        let StartedCatalogSession { catalog, started } = start_catalog_session::execute(
            StartCatalogSession {
                profile_id: self.profile_id,
                session: session.clone(),
                membership: CatalogMembership::Any,
            },
            &self.client,
        )
        .await?;
        if started {
            self.refresh_catalog().await?;
        } else {
            self.catalog = catalog;
        }
        self.open(session, None, renderer).await?;
        self.refresh_local_sessions().await
    }

    async fn kill(
        &mut self,
        session: &HostSession,
        renderer: &ShellRenderer,
    ) -> anyhow::Result<()> {
        self.client.delete_session(session).await?;
        if self.sessions.remove(session) {
            self.save()?;
        }
        self.reconcile(renderer).await?;
        self.refresh_catalog().await?;
        self.refresh_local_sessions().await
    }

    async fn follow(
        &mut self,
        update: ServerUpdate,
        renderer: &ShellRenderer,
    ) -> anyhow::Result<()> {
        match update {
            ServerUpdate::Desktop(DesktopEvent::Disconnected { message, .. }) => {
                self.connection.lost(message);
            }
            ServerUpdate::Desktop(event) => self.follow_desktop(event, renderer).await?,
            ServerUpdate::Activity(snapshot) => {
                if let DesktopEvent::SessionTitles(titles) = DesktopEvent::session_titles(&snapshot)
                    && titles != self.session_titles
                {
                    self.session_titles = titles;
                    self.retitle(renderer).await?;
                }
                // Attention keeps its last known state while activity is unavailable.
                if let TerminalActivitySnapshot::Known(activities) = snapshot {
                    renderer.notify(ShellCommand::Activity(activities)).await;
                }
            }
            ServerUpdate::Agents(snapshot) => {
                renderer.notify(ShellCommand::Agents(snapshot)).await;
            }
            ServerUpdate::AppItems(feeds) => {
                renderer.notify(ShellCommand::AppItems(feeds)).await;
            }
            ServerUpdate::AppNames(names) => {
                renderer.notify(ShellCommand::AppNames(names)).await;
            }
            // Closing a failed turn in the session window's Agents panel takes it out of the inbox.
            ServerUpdate::AgentThreads(history) => {
                renderer.notify(ShellCommand::AgentThreads(history)).await;
            }
            // The quake's inbox holds only what needs the owner now, without usage or branches.
            ServerUpdate::Usage(_) | ServerUpdate::Branches(_) => {}
            ServerUpdate::CatalogChanged => {
                self.catalog_refresh.changed(tokio::time::Instant::now());
            }
        }
        Ok(())
    }

    /// Follows the server's hosts and tab title setting, reconnecting first when the server was
    /// lost.
    async fn follow_desktop(
        &mut self,
        event: DesktopEvent,
        renderer: &ShellRenderer,
    ) -> anyhow::Result<()> {
        let connected = self.connection.connected() || self.reconnect().await;
        match event {
            DesktopEvent::RemoteHosts(hosts) => {
                self.catalog.remote_hosts = hosts;
                // Otherwise the retry of the failed reconnect catches up.
                if connected {
                    self.catch_up(renderer).await?;
                }
                Ok(())
            }
            DesktopEvent::TabTitleMode(mode) if mode != *self.tab_title_mode.borrow() => {
                self.tab_title_mode.send_replace(mode);
                self.retitle(renderer).await
            }
            _ => Ok(()),
        }
    }

    /// Reconnects the quake's requests and reads this machine's sessions again; a failure is named
    /// and retried. Returns whether it reconnected.
    async fn reconnect(&mut self) -> bool {
        let reconnected = async {
            self.client.reconnect().await?;
            self.refresh_local_sessions().await
        }
        .await;
        self.connection.reconnected(reconnected)
    }

    /// Tries a failed reconnect again and, once it works, catches up on what changed meanwhile.
    async fn retry_reconnect(&mut self, renderer: &ShellRenderer) -> anyhow::Result<()> {
        if self.reconnect().await {
            self.catch_up(renderer).await
        } else {
            Ok(())
        }
    }

    /// Reads the catalog again, forgets the sessions that ended, and matches the window's tabs and
    /// their titles to what remains.
    async fn catch_up(&mut self, renderer: &ShellRenderer) -> anyhow::Result<()> {
        self.refresh_catalog().await?;
        self.forget_ended()?;
        self.reconcile(renderer).await?;
        self.retitle(renderer).await
    }

    /// Matches the window's session tabs to the quake's sessions, in order.
    async fn reconcile(&self, renderer: &ShellRenderer) -> anyhow::Result<()> {
        let inventory = renderer.tabs().await?;
        let expected = self.sessions.as_slice();
        let close: Vec<u64> = inventory
            .iter()
            .filter(|tab| {
                tab.session
                    .as_ref()
                    .is_some_and(|session| !expected.contains(session))
            })
            .map(|tab| tab.id)
            .collect();
        let create: Vec<NativeSessionTab> = expected
            .iter()
            .filter(|session| {
                !inventory
                    .iter()
                    .any(|tab| tab.session.as_ref() == Some(*session))
            })
            .map(|session| self.session_tab(session))
            .collect();
        let ordered = inventory
            .iter()
            .filter_map(|tab| tab.session.as_ref())
            .eq(expected);
        if close.is_empty() && create.is_empty() && ordered {
            return Ok(());
        }
        renderer
            .update_tabs(&NativeTabUpdate {
                close,
                create,
                order: expected.iter().map(session_tab_key).collect(),
            })
            .await
    }

    fn session_tab(&self, session: &HostSession) -> NativeSessionTab {
        NativeSessionTab {
            key: session_tab_key(session),
            session: session.clone(),
            title: self.tab_title(session),
            project: self.project(session),
        }
    }

    /// Gives each session tab the title the tab title mode composes.
    async fn retitle(&self, renderer: &ShellRenderer) -> anyhow::Result<()> {
        for tab in renderer.tabs().await? {
            let Some(session) = &tab.session else {
                continue;
            };
            let title = self.tab_title(session);
            if tab.title != title {
                renderer.set_tab_title(tab.id, &title).await?;
            }
        }
        Ok(())
    }

    fn tab_title(&self, session: &HostSession) -> String {
        session_tab_title(
            *self.tab_title_mode.borrow(),
            session,
            self.session_titles.get(session),
            &self.catalog.remote_hosts,
        )
    }

    fn project(&self, session: &HostSession) -> Option<NativeTabProject> {
        self.catalog
            .sessions
            .iter()
            .find(|entry| &entry.session == session)
            .map(|entry| NativeTabProject {
                id: entry.project.clone(),
                name: entry.project_name.clone(),
                appearance: entry.appearance.clone(),
            })
    }

    /// Reads the catalog the server named as changed; a failure is logged and read again.
    async fn follow_catalog(&mut self, renderer: &ShellRenderer) {
        if let Err(error) = self.read_catalog(renderer).await {
            self.catalog_refresh.log(&error);
        }
    }

    async fn read_catalog(&mut self, renderer: &ShellRenderer) -> anyhow::Result<()> {
        let read = self.refresh_catalog().await;
        let stale = self
            .catalog_refresh
            .settle(&read, tokio::time::Instant::now());
        if let Some(stale) = stale {
            self.connection.withdraw(&stale);
        }
        if read.is_ok() {
            renderer.notify(ShellCommand::CatalogRead).await;
        }
        read
    }

    /// Reads the catalog again, moving to the profile that replaces the quake's own when that was
    /// deleted.
    async fn refresh_catalog(&mut self) -> anyhow::Result<()> {
        let AvailableCatalog {
            profile_id,
            catalog,
        } = read_available_catalog::execute(self.profile_id, &self.client).await?;
        self.use_profile(profile_id)?;
        self.catalog = catalog;
        Ok(())
    }

    /// Saves the quake's profile, then uses it.
    fn use_profile(&mut self, profile_id: ProfileId) -> anyhow::Result<()> {
        if profile_id == self.profile_id {
            return Ok(());
        }
        self.settings.save(&self.settings_with(profile_id))?;
        self.profile_id = profile_id;
        Ok(())
    }

    async fn refresh_local_sessions(&mut self) -> anyhow::Result<()> {
        self.local_sessions = self.client.local_sessions().await?;
        Ok(())
    }

    /// Saves the session the window shows, which a hidden window leaves as it was.
    fn remember_shown(&mut self, viewed: Option<&HostSession>) -> anyhow::Result<()> {
        let Some(session) = viewed.filter(|session| self.sessions.contains(session)) else {
            return Ok(());
        };
        if self.shown.as_ref() == Some(session) {
            return Ok(());
        }
        self.shown = Some(session.clone());
        self.save()
    }

    fn save(&self) -> anyhow::Result<()> {
        self.settings.save(&self.settings_with(self.profile_id))
    }

    fn settings_with(&self, profile_id: ProfileId) -> QuakeSettings {
        QuakeSettings {
            profile: Some(profile_id),
            sessions: self.sessions.as_slice().to_vec(),
            shown: self
                .shown
                .clone()
                .filter(|session| self.sessions.contains(session)),
            startup_scratch: self.startup_scratch.clone(),
        }
    }

    fn report(&mut self, result: anyhow::Result<()>) {
        if let Err(error) = result {
            tracing::warn!(error = format!("{error:#}"), "the quake request failed");
            self.connection.report(&error);
        }
    }

    /// Names the quake's sessions on every host, so the server reports their attention.
    fn activity_subscriptions(
        &self,
        viewed: Option<&HostSession>,
    ) -> TerminalActivitySubscriptions {
        TerminalActivitySubscriptions::from_sessions(self.sessions.as_slice(), viewed)
    }

    /// The running sessions outside every project, as [`quake_sessions::sessions_outside_projects`]
    /// finds them.
    fn sessions_outside_projects(&self) -> Vec<HostSession> {
        quake_sessions::sessions_outside_projects(&self.local_sessions, &self.catalog)
    }

    fn status(&self) -> DesktopStatus {
        DesktopStatus {
            profiles: self
                .catalog
                .profiles
                .iter()
                .map(|profile| ProfileChoice {
                    id: profile.id(),
                    name: profile.name().to_string(),
                })
                .collect(),
            profile_id: Some(self.profile_id),
            connected: self.connection.connected(),
            message: self.connection.message().to_owned(),
            activity: String::new(),
            offline_hosts: self
                .catalog
                .remote_hosts
                .iter()
                .filter(|state| matches!(state.listing, RemoteHostListing::Unreachable { .. }))
                .map(|state| state.host.clone())
                .collect(),
        }
    }
}

/// What the quake waits on: the window's events, `None` once it dropped their sender, the
/// server's updates, the next try of a failed reconnect, the next reading of the catalog, and,
/// while a wake waits for its host, the next try of the hosts.
enum Input {
    Window(Option<ShellEvent>),
    Server(ServerUpdate),
    RetryReconnect,
    CatalogRefresh,
    WakeCheck,
}

fn session_on(host: Option<&RemoteHost>, name: SessionName) -> HostSession {
    match host {
        Some(host) => HostSession::remote(host.clone(), name),
        None => HostSession::local(name),
    }
}

fn configured_hosts(catalog: &TerminalCatalog) -> Vec<RemoteHost> {
    catalog
        .remote_hosts
        .iter()
        .map(|state| state.host.clone())
        .collect()
}
