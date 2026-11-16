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

pub mod dock;
pub mod dock_bus;
pub mod list;
pub mod project_hosts;
pub mod sessions;
mod settings;
mod startup;

use std::{collections::HashMap, path::PathBuf};

use anyhow::Context as _;
use mimux_application::ghostty::{
    DesktopEvent,
    ports::{
        DesktopClient as _, DesktopRenderer as _, DesktopSettings as _, NativeSessionTab,
        NativeTabCloseReason, NativeTabProject, NativeTabUpdate,
    },
    require_persistent_sessions,
    select_desktop_profile::{self, SelectDesktopProfile},
    session_tab_title,
};
use mimux_models::{
    HostSession, ProfileId, Project, ProjectId, RemoteHost, RemoteHostListing, RemoteHostSessions,
    ScratchSessionBase, SessionName, TerminalTabTitleMode,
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
        PublishedOnce, ServerConnection, ServerFollower, SessionTabKeys, close_pickers,
        focus_session, replace_if_changed,
    },
    desktop::{
        client::RpcDesktopClient,
        renderer::ShellRenderer,
        server_updates::{AgentsInterest, Interests, ServerUpdate},
        settings::DesktopSettingsFile,
        uploads,
    },
    server_access::ServerAccess,
    window_shell::{
        DesktopStatus, LaunchTabs, ProfileChoice, RequestedProfile, ShellCommand, ShellEvent,
        palette::{PaletteOutcome, PaletteReply, PaletteRequest, PaletteRequestKind},
    },
};

/// The quake names its scratch sessions `quake`, then `quake-1`, `quake-2`, and so on.
const SCRATCH_SESSION_BASE: &str = "quake";
const TAB_KEYS: SessionTabKeys = SessionTabKeys::new("quake:");

/// What the quake needs from the composition root.
pub struct QuakeOptions {
    pub access: ServerAccess,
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
    sessions: QuakeSessions,
    /// The session the quake showed last, which it shows again at launch.
    shown: Option<HostSession>,
    /// The scratch session the quake started on this machine for each startup project.
    startup_scratch: StartupScratchSessions,
    local_sessions: Vec<SessionName>,
    /// The shared tab title setting, which shapes each tab's title with its program's.
    tab_title_mode: TerminalTabTitleMode,
    /// The program titles the server last reported for the quake's sessions.
    session_titles: HashMap<HostSession, TerminalTitle>,
    connection: ServerConnection,
    /// Why configured startup projects did not open, until [`Self::run`] logs it.
    startup_report: StartupReport,
}

impl QuakeTask {
    /// Connects, checks the terminal lifecycle, reads the catalog, opens a scratch session for each
    /// configured startup project, and keeps the saved sessions that still run.
    pub async fn start(options: QuakeOptions) -> anyhow::Result<Self> {
        let QuakeOptions {
            access,
            port,
            configuration,
        } = options;
        let client = RpcDesktopClient::connect(access.clone())
            .await
            .with_context(|| format!("connecting to the Mimux server on port {port}"))?;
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
        let mut catalog = client.catalog(profile_id).await?;
        let mut local_sessions = client.local_sessions().await?;
        let startup = startup_sessions(
            &client,
            &configuration,
            &local_sessions,
            &base,
            &saved.startup_scratch,
        )
        .await;
        if startup.started {
            // Starting sessions changed what this machine runs and what the catalog shows live.
            catalog = client.catalog(profile_id).await?;
            local_sessions = client.local_sessions().await?;
        }
        let restored = saved
            .sessions
            .into_iter()
            .filter(|session| still_runs(session, &local_sessions, &catalog.remote_hosts));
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
            sessions,
            shown,
            startup_scratch: startup.scratch,
            local_sessions,
            tab_title_mode: TerminalTabTitleMode::default(),
            session_titles: HashMap::new(),
            connection: ServerConnection::new(startup.report.notice()),
            startup_report: startup.report,
        };
        task.save()?;
        Ok(task)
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
        let upload_commands = commands.clone();
        let renderer = ShellRenderer::new(commands);
        let mut viewed: Option<HostSession> = None;
        let (activity, activity_interest) = watch::channel(self.activity_subscriptions(None));
        let mut follower = ServerFollower::spawn(
            self.access.clone(),
            Interests {
                subscription: None,
                activity: activity_interest,
                agents: AgentsInterest::Agents,
                usage: false,
                app_items: false,
            },
        );
        let restored = self.restore(&renderer).await;
        self.report(restored);
        let mut status = PublishedOnce::default();
        let mut catalog = PublishedOnce::default();
        let mut outside = PublishedOnce::default();
        let mut reply: Option<PaletteReply> = None;
        loop {
            status
                .notify(&renderer, &self.status(), ShellCommand::Status)
                .await;
            catalog
                .notify(&renderer, &self.catalog, ShellCommand::Catalog)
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
            let input = tokio::select! {
                event = events.recv() => Input::Window(event),
                Some(update) = follower.next() => Input::Server(update),
                () = self.connection.retry_due() => Input::RetryReconnect,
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
                Input::Window(Some(ShellEvent::Upload(request))) => {
                    uploads::answer(&self.access, request, &upload_commands);
                    Ok(())
                }
                Input::Window(Some(event)) => self.answer_window(event, &renderer).await,
                Input::Server(update) => self.follow(update, &renderer).await,
                Input::RetryReconnect => self.retry_reconnect(&renderer).await,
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
            ShellEvent::Closed { key, reason } => self.closed(&key, reason, renderer).await,
            ShellEvent::NewTab => self.show_picker(renderer).await,
            ShellEvent::Open(open) => {
                self.open(open.session, open.insert_after.as_ref(), renderer)
                    .await
            }
            ShellEvent::StartScratch { host, insert_after } => {
                self.start_scratch(host.as_ref(), insert_after.as_ref(), renderer)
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
            ShellEvent::SelectProfile(profile) => self.select_profile(profile).await,
            // The quake shows no profile selector, Agents panel, or task picker and is not
            // summoned; the run loop answers the rest.
            ShellEvent::SummarizeProfiles
            | ShellEvent::Summon(_)
            | ShellEvent::Agent(_)
            | ShellEvent::MoveTabs(_)
            | ShellEvent::Palette(_)
            | ShellEvent::Upload(_)
            | ShellEvent::TaskPicker(_)
            | ShellEvent::Viewed(_)
            | ShellEvent::WindowClosing => Ok(()),
        }
    }

    /// Shows the startup and restored sessions, starting a scratch session on this machine when
    /// the quake holds none, and replaces the startup picker with the session to show at launch,
    /// else the first, or the quake's own list.
    async fn restore(&mut self, renderer: &ShellRenderer) -> anyhow::Result<()> {
        let started = if self.sessions.as_slice().is_empty() {
            self.start_scratch_session(None, None).await.map(|_| ())
        } else {
            Ok(())
        };
        self.reconcile(renderer).await?;
        if let Some(session) = self.shown_at_launch() {
            focus_session(renderer, TAB_KEYS, session).await?;
        }
        close_pickers(renderer, TAB_KEYS).await?;
        started
    }

    /// A user's close forgets the session; a stopped terminal leaves its tab, showing why, while
    /// the session's machine still runs it, and the session leaves once it ended.
    async fn closed(
        &mut self,
        key: &str,
        reason: NativeTabCloseReason,
        renderer: &ShellRenderer,
    ) -> anyhow::Result<()> {
        let Some(session) = TAB_KEYS.session(key) else {
            return Ok(());
        };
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
        if self
            .sessions
            .forget_ended(|session| still_runs(session, local_sessions, remote_hosts))
        {
            self.save()?;
        }
        Ok(())
    }

    async fn show_picker(&mut self, renderer: &ShellRenderer) -> anyhow::Result<()> {
        self.refresh_sessions(renderer).await?;
        let tabs = renderer.tabs().await?;
        match tabs.iter().find(|tab| !TAB_KEYS.is_session(&tab.key)) {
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
            let key = TAB_KEYS.key(&session);
            if let Some(tab) = renderer.tabs().await?.iter().find(|tab| tab.key == key) {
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
        focus_session(renderer, TAB_KEYS, &session).await?;
        close_pickers(renderer, TAB_KEYS).await
    }

    async fn start_scratch(
        &mut self,
        host: Option<&RemoteHost>,
        insert_after: Option<&HostSession>,
        renderer: &ShellRenderer,
    ) -> anyhow::Result<()> {
        let session = self.start_scratch_session(host, insert_after).await?;
        self.open(session, insert_after, renderer).await?;
        self.refresh_local_sessions().await
    }

    /// Starts a scratch session and adds it to the quake right after `insert_after`, or else
    /// after its machine's last session, saved but not yet shown.
    async fn start_scratch_session(
        &mut self,
        host: Option<&RemoteHost>,
        insert_after: Option<&HostSession>,
    ) -> anyhow::Result<HostSession> {
        self.sessions.ensure_room()?;
        let session = self
            .client
            .start_scratch_session(&self.base, host)
            .await
            .with_context(|| match host {
                Some(host) => format!("starting a session on {host}"),
                None => "starting a session on this machine".to_owned(),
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
        let project = active_project(&projects, project_id, "start")?;
        let running = match host {
            None => self.client.local_sessions().await?,
            Some(host) => match listing(&self.catalog.remote_hosts, host) {
                Some(RemoteHostListing::Running(names)) => names.clone(),
                Some(RemoteHostListing::Pending | RemoteHostListing::Unreachable { .. }) | None => {
                    anyhow::bail!("{host} is not answering")
                }
            },
        };
        let name = next_free_session(project, &projects, &running)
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
        let project = active_project(&projects, project_id, "open")?;
        let name = SessionName::from(project.mux_session_name().clone());
        let running = match host {
            None => self.client.local_sessions().await?.contains(&name),
            Some(host) => {
                listing(&self.catalog.remote_hosts, host).is_some_and(|listing| listing.runs(&name))
            }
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
        self.catalog = self.client.catalog(profile_id).await?;
        self.profile_id = profile_id;
        self.save()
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

    /// Opens a catalog session, starting it in its project first when its machine does not run
    /// it; a remote one starts only once its host's latest listing shows it missing.
    async fn attach_or_start(
        &mut self,
        session: HostSession,
        renderer: &ShellRenderer,
    ) -> anyhow::Result<()> {
        self.sessions.ensure_room_for(&session)?;
        let catalog = self.client.catalog(self.profile_id).await?;
        let should_start = catalog
            .sessions
            .iter()
            .find(|entry| entry.session == session)
            .is_some_and(|entry| match session.host() {
                None => !entry.live,
                Some(host) => listing(&catalog.remote_hosts, host)
                    .is_some_and(|listing| listing.lists_as_ended(session.name())),
            });
        if should_start {
            self.client.ensure_session(&session).await?;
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
            // The quake has no Agents panel to show threads, usage, or apps' items in.
            ServerUpdate::AgentThreads(_)
            | ServerUpdate::Usage(_)
            | ServerUpdate::AppItems(_)
            | ServerUpdate::AppNames(_) => {}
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
            DesktopEvent::TabTitleMode(mode) if mode != self.tab_title_mode => {
                self.tab_title_mode = mode;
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
        let expected: Vec<String> = self
            .sessions
            .as_slice()
            .iter()
            .map(|session| TAB_KEYS.key(session))
            .collect();
        let close: Vec<u64> = inventory
            .iter()
            .filter(|tab| TAB_KEYS.is_session(&tab.key) && !expected.contains(&tab.key))
            .map(|tab| tab.id)
            .collect();
        let create: Vec<NativeSessionTab> = self
            .sessions
            .as_slice()
            .iter()
            .filter(|session| {
                let key = TAB_KEYS.key(session);
                !inventory.iter().any(|tab| tab.key == key)
            })
            .map(|session| self.session_tab(session))
            .collect();
        let ordered = inventory
            .iter()
            .filter(|tab| TAB_KEYS.is_session(&tab.key))
            .map(|tab| tab.key.as_str())
            .eq(expected.iter().map(String::as_str));
        if close.is_empty() && create.is_empty() && ordered {
            return Ok(());
        }
        renderer
            .update_tabs(&NativeTabUpdate {
                close,
                create,
                order: expected,
            })
            .await
    }

    fn session_tab(&self, session: &HostSession) -> NativeSessionTab {
        NativeSessionTab {
            key: TAB_KEYS.key(session),
            session: session.clone(),
            title: self.tab_title(session),
            project: self.project(session),
        }
    }

    /// Gives each session tab the title the tab title mode composes.
    async fn retitle(&self, renderer: &ShellRenderer) -> anyhow::Result<()> {
        for tab in renderer.tabs().await? {
            let Some(session) = TAB_KEYS.session(&tab.key) else {
                continue;
            };
            let title = self.tab_title(&session);
            if tab.title != title {
                renderer.set_tab_title(tab.id, &title).await?;
            }
        }
        Ok(())
    }

    fn tab_title(&self, session: &HostSession) -> String {
        session_tab_title(
            self.tab_title_mode,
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

    async fn refresh_catalog(&mut self) -> anyhow::Result<()> {
        self.catalog = self.client.catalog(self.profile_id).await?;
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
        self.settings.save(&QuakeSettings {
            profile: Some(self.profile_id),
            sessions: self.sessions.as_slice().to_vec(),
            shown: self
                .shown
                .clone()
                .filter(|session| self.sessions.contains(session)),
            startup_scratch: self.startup_scratch.clone(),
        })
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

    /// Sessions that run on this machine or, by their latest listing, on a configured host, and
    /// that belong to no project the catalog knows and are no scratch companion.
    fn sessions_outside_projects(&self) -> Vec<HostSession> {
        let outside = |session: &HostSession| {
            !ScratchSessionBase::is_companion(session.name())
                && !self
                    .catalog
                    .sessions
                    .iter()
                    .any(|entry| &entry.session == session)
        };
        let local = self
            .local_sessions
            .iter()
            .map(|name| HostSession::local(name.clone()));
        let remote = self.catalog.remote_hosts.iter().flat_map(|state| {
            let names = match &state.listing {
                RemoteHostListing::Running(names) => names.as_slice(),
                RemoteHostListing::Pending | RemoteHostListing::Unreachable { .. } => &[],
            };
            names
                .iter()
                .map(|name| HostSession::remote(state.host.clone(), name.clone()))
        });
        local.chain(remote).filter(outside).collect()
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
/// server's updates, and the next try of a failed reconnect.
enum Input {
    Window(Option<ShellEvent>),
    Server(ServerUpdate),
    RetryReconnect,
}

/// A saved session runs when its machine lists it: this machine's current sessions, or a
/// configured host whose latest listing does not show it ended.
fn still_runs(
    session: &HostSession,
    local_sessions: &[SessionName],
    remote_hosts: &[RemoteHostSessions],
) -> bool {
    match session.host() {
        None => local_sessions.contains(session.name()),
        Some(host) => listing(remote_hosts, host)
            .is_some_and(|listing| !listing.lists_as_ended(session.name())),
    }
}

/// The latest listing of `host`, absent while the server configures no such host.
fn listing<'a>(
    remote_hosts: &'a [RemoteHostSessions],
    host: &RemoteHost,
) -> Option<&'a RemoteHostListing> {
    remote_hosts
        .iter()
        .find(|state| &state.host == host)
        .map(|state| &state.listing)
}

fn session_on(host: Option<&RemoteHost>, name: SessionName) -> HostSession {
    match host {
        Some(host) => HostSession::remote(host.clone(), name),
        None => HostSession::local(name),
    }
}

/// The project `project_id` names among `projects`, unless it is gone or paused; `verb` names
/// what the user asked to do with its sessions.
fn active_project<'a>(
    projects: &'a [Project],
    project_id: &ProjectId,
    verb: &str,
) -> anyhow::Result<&'a Project> {
    let project = projects
        .iter()
        .find(|project| project.id() == project_id)
        .with_context(|| format!("project {project_id} no longer exists"))?;
    anyhow::ensure!(
        project.is_active(),
        "{} is paused; resume it to {verb} its sessions",
        project.display_name()
    );
    Ok(project)
}

/// The project's lowest numbered session, `<session>-N`, that `running` lacks and that no active
/// project takes as its own session name.
fn next_free_session(
    project: &Project,
    projects: &[Project],
    running: &[SessionName],
) -> Option<SessionName> {
    let canonical_names: Vec<SessionName> = projects
        .iter()
        .filter(|project| project.is_active())
        .map(|project| SessionName::from(project.mux_session_name().clone()))
        .collect();
    let base = project.mux_session_name();
    base.first_free_session_index(running.iter().chain(&canonical_names))
        .map(|index| base.session_name(index))
}

fn configured_hosts(catalog: &TerminalCatalog) -> Vec<RemoteHost> {
    catalog
        .remote_hosts
        .iter()
        .map(|state| state.host.clone())
        .collect()
}

#[cfg(test)]
mod tests {
    use mimux_models::ProjectStatus;

    use super::*;
    use crate::test_fixtures::{host, local, project_id, remote, session_name};

    #[test]
    fn only_a_current_listing_proves_a_saved_session_ended() {
        let listing = |listing| RemoteHostSessions {
            connection: mimux_models::RemoteHostConnection::default(),
            host: host("notebook"),
            listing,
        };
        let remote = remote("notebook", "quake");
        for (hosts, runs) in [
            (
                vec![listing(RemoteHostListing::Running(vec![session_name(
                    "quake",
                )]))],
                true,
            ),
            (vec![listing(RemoteHostListing::Running(Vec::new()))], false),
            (vec![listing(RemoteHostListing::Pending)], true),
            (
                vec![listing(RemoteHostListing::Unreachable {
                    reason: "refused".to_owned(),
                    last_known_sessions: Vec::new(),
                })],
                true,
            ),
            (Vec::new(), false),
        ] {
            assert_eq!(still_runs(&remote, &[], &hosts), runs, "{hosts:?}");
        }
        let local = local("quake");
        assert!(still_runs(&local, &[session_name("quake")], &[]));
        assert!(!still_runs(&local, &[session_name("quake-1")], &[]));
    }

    #[test]
    fn a_project_shell_takes_the_lowest_numbered_name_no_session_or_active_project_holds() {
        let project = |id: &str, name: &str, status| {
            Project::new(
                project_id(id),
                mimux_models::ProjectName::try_new(name.to_owned()).unwrap(),
                mimux_models::ProjectMuxSessionName::try_new(name.to_owned()).unwrap(),
                mimux_models::ProjectPath::try_new(format!("/{name}").into()).unwrap(),
                None,
                status,
            )
        };
        let alpha = project("ALP", "alpha", ProjectStatus::Active);
        let projects = [
            alpha.clone(),
            project("ALT", "alpha-2", ProjectStatus::Active),
            project("PAU", "alpha-3", ProjectStatus::Paused),
        ];
        let next = |running: &[&str]| {
            let running: Vec<SessionName> = running.iter().map(|name| session_name(name)).collect();
            next_free_session(&alpha, &projects, &running).map(|name| name.to_string())
        };
        assert_eq!(next(&[]).as_deref(), Some("alpha-1"), "always numbered");
        assert_eq!(
            next(&["alpha", "alpha-1"]).as_deref(),
            Some("alpha-3"),
            "alpha-2 is another project's own session; a paused project holds none"
        );
        assert_eq!(next(&["alpha-1", "alpha-3"]).as_deref(), Some("alpha-4"));
    }
}
