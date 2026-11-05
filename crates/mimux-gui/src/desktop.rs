//! The desktop task: follows the selected profile's saved tabs and drives the window through
//! [`ShellCommand`]s in-process.
//!
//! [`DesktopTask::start`] connects and selects the profile before the window opens, so startup
//! failures print like other launch errors. [`DesktopTask::run`] then answers [`ShellEvent`]s,
//! server updates, settings pickers' [`requests`], and the window's [`appearance`] editor on the
//! caller's Tokio runtime until the window closes. A failed picker request leaves its message in
//! the window's [`DesktopStatus`] and the desktop carries on.

mod agents;
pub mod appearance;
pub(crate) mod client;
pub(crate) mod renderer;
pub mod requests;
pub(crate) mod server_updates;
pub(crate) mod settings;
pub(crate) mod uploads;

use std::{path::PathBuf, time::Duration};

use anyhow::Context as _;
use mimux_application::ghostty::{
    Desktop, DesktopEvent, DesktopSubscription, apply_desktop_event, change_desktop_profile,
    execute_desktop_action::{self, ExecuteDesktopAction},
    initialize_desktop::{self, InitializeDesktop},
    kill_desktop_session, open_available_desktop_session, open_desktop_session,
    select_desktop_profile::{self, SelectDesktopProfile},
};
use mimux_models::{
    HostSession, Profile, ProfileId, RemoteHost,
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
        change_watch::SharedAppearanceWatch, shared,
    },
    client::RpcDesktopClient,
    renderer::ShellRenderer,
    requests::{DesktopRequest, DesktopRequests, PickerAction},
    server_updates::{Interests, ServerUpdate, follow_server_updates},
    settings::DesktopSettingsFile,
};
use crate::{
    server_access::ServerAccess,
    window_shell::{
        DesktopStatus, ProfileChoice, ShellCommand, ShellEvent,
        agents::{AgentOutcome, AgentReply, AgentRequest, AgentRequestKind},
        palette::{PaletteOutcome, PaletteReply, PaletteRequest, PaletteRequestKind},
    },
};

/// Server updates waiting for the desktop; a full queue holds the streams back.
const UPDATE_CAPACITY: usize = 16;
/// How long a stopping desktop lets its streams close before abandoning them.
const UPDATES_STOP_TIMEOUT: Duration = Duration::from_secs(1);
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
    /// Mimux's configuration file; the desktop keeps its settings beside it under `gui/<port>/`.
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
    desktop: Desktop,
    read_inherited: fn() -> InheritedAppearance,
    requests: Option<DesktopRequests>,
    /// The owner of the appearance editor's previews: this process.
    editor_owner: PreviewOwner,
    appearance: Option<AppearanceRequests>,
}

impl DesktopTask {
    /// Connects, checks the terminal lifecycle, selects the profile, and reads its catalog.
    pub async fn start(options: DesktopOptions) -> anyhow::Result<Self> {
        Self::start_with_settings(options, false).await
    }

    /// Initializes the quake's appearance editor without remembering a main-window profile.
    pub async fn start_appearance(options: DesktopOptions) -> anyhow::Result<Self> {
        Self::start_with_settings(options, true).await
    }

    async fn start_with_settings(
        options: DesktopOptions,
        keep_profile: bool,
    ) -> anyhow::Result<Self> {
        let DesktopOptions {
            access,
            port,
            profile,
            configuration,
            inherited: read_inherited,
        } = options;
        let client = RpcDesktopClient::connect(access.clone())
            .await
            .with_context(|| format!("connecting to the Mimux server on port {port}"))?;
        let mut settings = DesktopSettingsFile::new(&configuration, port);
        if keep_profile {
            settings.keep_profile();
        }
        let editor_owner = PreviewOwner::try_new(std::process::id())
            .context("the process id cannot own appearance previews")?;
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
            desktop,
            read_inherited,
            requests: None,
            editor_owner,
            appearance: None,
        })
    }

    /// Answers settings pickers' `requests`, which the window's settings bus queues, while running.
    pub fn answer_requests(&mut self, requests: DesktopRequests) {
        self.requests = Some(requests);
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
    /// leaving saved tabs as they are. `commands` reaches the window shell on the GTK main thread.
    pub async fn run(
        mut self,
        commands: mpsc::Sender<ShellCommand>,
        events: mpsc::UnboundedReceiver<ShellEvent>,
    ) -> anyhow::Result<()> {
        let summaries_commands = commands.clone();
        let renderer = ShellRenderer::new(commands);
        let mut viewed: Option<HostSession> = None;
        let mut summarizing: Option<JoinHandle<()>> = None;
        let (subscription, subscription_interest) = watch::channel(self.desktop.subscription());
        let (activity, activity_interest) =
            watch::channel(self.desktop.activity_subscriptions(None));
        let (updates_sender, updates) = mpsc::channel(UPDATE_CAPACITY);
        let follower = follow(
            &self.access,
            subscription_interest,
            activity_interest,
            updates_sender,
        );
        let mut published = Published::default();
        let mut reply: Option<PaletteReply> = None;
        let mut sources = InputSources {
            events,
            updates,
            shared_appearance: self.watch_shared_appearance().await?,
            preview_liveness: preview_liveness_timer(),
        };
        let shared = self.read_shared_appearance().await;
        self.report(shared);
        loop {
            self.publish(&mut published, reply.take(), &renderer).await;
            let result = match self.next_input(&mut sources).await {
                Input::Window(None | Some(ShellEvent::WindowClosing)) => break,
                Input::Window(Some(ShellEvent::Viewed(session))) => {
                    viewed = session;
                    Ok(())
                }
                Input::Window(Some(ShellEvent::Closed { key, reason })) => {
                    self.apply(DesktopEvent::Closed { key, reason }, &renderer)
                        .await
                }
                Input::Window(Some(ShellEvent::NewTab)) => {
                    self.apply(DesktopEvent::NewTab, &renderer).await
                }
                Input::Window(Some(ShellEvent::Open(session))) => {
                    open_desktop_session::execute(
                        session,
                        &mut self.desktop,
                        &self.client,
                        &renderer,
                    )
                    .await
                }
                Input::Window(Some(ShellEvent::SelectProfile(profile))) => {
                    self.select_profile(profile).await
                }
                // The session window's palette starts sessions in projects only.
                Input::Window(Some(ShellEvent::StartScratch(_))) => Ok(()),
                Input::SharedAppearanceChanged => self.read_shared_appearance().await,
                Input::PreviewLiveness => self.end_preview_without_processes().await,
                Input::Window(Some(ShellEvent::SummarizeProfiles)) => {
                    self.summarize_profiles(&mut summarizing, &summaries_commands);
                    Ok(())
                }
                Input::Window(Some(ShellEvent::Palette(request))) => {
                    reply = Some(self.answer_palette(request, &renderer).await);
                    Ok(())
                }
                Input::Window(Some(ShellEvent::Upload(request))) => {
                    uploads::answer(&self.access, request, &summaries_commands);
                    Ok(())
                }
                Input::Window(Some(ShellEvent::Agent(request))) => {
                    self.answer_agent_panel(request, &renderer, &summaries_commands)
                        .await
                }
                Input::Server(update) => self.follow(update, &renderer).await,
                Input::Request(request) => {
                    self.answer_request(request, &renderer).await;
                    Ok(())
                }
                Input::Editor(request) => self.answer_editor(request, &renderer).await,
            };
            self.report(result);
            replace_if_changed(&subscription, self.desktop.subscription());
            replace_if_changed(
                &activity,
                self.desktop.activity_subscriptions(viewed.as_ref()),
            );
        }
        drop(sources);
        self.end_preview(&renderer).await;
        if let Some(summarizing) = summarizing {
            summarizing.abort();
        }
        stop_following(follower).await;
        Ok(())
    }

    /// Answers the quake's editor without following or changing the main window's saved tabs.
    pub async fn run_appearance(
        mut self,
        commands: mpsc::Sender<ShellCommand>,
        stop: tokio_util::sync::CancellationToken,
    ) -> anyhow::Result<()> {
        let renderer = ShellRenderer::new(commands);
        let (_activity, activity_interest) =
            watch::channel(TerminalActivitySubscriptions::default());
        let (updates_sender, mut updates) = mpsc::channel(UPDATE_CAPACITY);
        let follower = tokio::spawn(follow_server_updates(
            self.access.clone(),
            Interests {
                subscription: None,
                activity: activity_interest,
                agents: false,
                usage: false,
                app_items: false,
            },
            updates_sender,
        ));
        let shared_appearance = self.watch_shared_appearance().await?;
        let mut preview_liveness = preview_liveness_timer();
        self.read_shared_appearance().await?;
        loop {
            let state = self.desktop.state();
            let previewing = state.preview_owner.is_some();
            if let Some(appearance) = &self.appearance {
                appearance.publish(&state, self.desktop.saved_appearance());
            }
            tokio::select! {
                () = stop.cancelled() => break,
                request = next_editor_request(&mut self.appearance) => { self.answer_editor(request, &renderer).await?; }
                Some(ServerUpdate::Desktop(DesktopEvent::TabTitleMode(mode))) = updates.recv() => {
                    self.desktop.synchronize_tab_title_mode(mode);
                }
                () = shared_appearance.changed() => self.read_shared_appearance().await?,
                _ = preview_liveness.tick(), if previewing => {
                    self.end_preview_without_processes().await?;
                }
            }
        }
        self.end_preview(&renderer).await;
        drop(updates);
        stop_following(follower).await;
        Ok(())
    }

    async fn watch_shared_appearance(&self) -> anyhow::Result<SharedAppearanceWatch> {
        SharedAppearanceWatch::start(shared::watched_files(&self.settings)?).await
    }

    async fn read_shared_appearance(&mut self) -> anyhow::Result<()> {
        shared::execute(&mut self.desktop, &self.settings, shared::Change::Read).await
    }

    /// Reads the shared appearance, which ends the preview, once its processes are gone.
    async fn end_preview_without_processes(&mut self) -> anyhow::Result<()> {
        if shared::preview_ended(&self.settings) {
            self.read_shared_appearance().await
        } else {
            Ok(())
        }
    }

    async fn next_input(&mut self, sources: &mut InputSources) -> Input {
        let previewing = self.desktop.state().preview_owner.is_some();
        tokio::select! {
            event = sources.events.recv() => Input::Window(event),
            Some(update) = sources.updates.recv() => Input::Server(update),
            Some(request) = next_request(&mut self.requests) => Input::Request(request),
            request = next_editor_request(&mut self.appearance) => Input::Editor(request),
            () = sources.shared_appearance.changed() => Input::SharedAppearanceChanged,
            _ = sources.preview_liveness.tick(), if previewing => Input::PreviewLiveness,
        }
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
        let status = desktop_status(&state);
        if published.status.as_ref() != Some(&status)
            && renderer.notify(ShellCommand::Status(status.clone())).await
        {
            published.status = Some(status);
        }
        let catalog = self.desktop.catalog();
        if published.catalog.as_ref() != Some(catalog)
            && renderer
                .notify(ShellCommand::Catalog(catalog.clone()))
                .await
        {
            published.catalog = Some(catalog.clone());
        }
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
    async fn end_preview(&mut self, _renderer: &ShellRenderer) {
        if let Err(error) = shared::execute(
            &mut self.desktop,
            &self.settings,
            shared::Change::ReleaseProcess,
        )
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
        // The last appearance read stays when reading panicked.
        if let Ok(inherited) = read_inherited_appearance(self.read_inherited).await {
            self.desktop.set_inherited(inherited);
        }
        let result = match request.action {
            PickerAction::State => {
                shared::execute(&mut self.desktop, &self.settings, shared::Change::Read).await
            }
            PickerAction::Preview { appearance, owner } => {
                shared::execute(
                    &mut self.desktop,
                    &self.settings,
                    shared::Change::Preview { appearance, owner },
                )
                .await
            }
            PickerAction::Save(owner) => {
                shared::execute(
                    &mut self.desktop,
                    &self.settings,
                    shared::Change::Save {
                        appearance: None,
                        owner,
                    },
                )
                .await
            }
            PickerAction::Revert(owner) => {
                shared::execute(
                    &mut self.desktop,
                    &self.settings,
                    shared::Change::Revert(owner),
                )
                .await
            }
            PickerAction::Desktop(action) => {
                match shared::execute(&mut self.desktop, &self.settings, shared::Change::Read).await
                {
                    Err(error) => Err(error),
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
                }
            }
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
    async fn answer_editor(
        &mut self,
        request: Option<AppearanceRequest>,
        renderer: &ShellRenderer,
    ) -> anyhow::Result<()> {
        match request {
            Some(request) => {
                self.answer_appearance_editor(request, renderer).await;
                Ok(())
            }
            None => self.release_appearance_editor(renderer).await,
        }
    }

    /// Answers the appearance editor; its failures go back to it instead of the status, as the
    /// palette's do. The inherited appearance is read again first, as for settings pickers.
    async fn answer_appearance_editor(
        &mut self,
        request: AppearanceRequest,
        _renderer: &ShellRenderer,
    ) {
        if let Ok(inherited) = read_inherited_appearance(self.read_inherited).await {
            self.desktop.set_inherited(inherited);
        }
        let owner = self.editor_owner;
        let result = match request.kind {
            AppearanceRequestKind::Refresh => {
                shared::execute(&mut self.desktop, &self.settings, shared::Change::Read).await
            }
            AppearanceRequestKind::Preview(appearance) => {
                shared::execute(
                    &mut self.desktop,
                    &self.settings,
                    shared::Change::Preview { appearance, owner },
                )
                .await
            }
            AppearanceRequestKind::Save(appearance) => {
                shared::execute(
                    &mut self.desktop,
                    &self.settings,
                    shared::Change::Save {
                        appearance: Some(appearance),
                        owner,
                    },
                )
                .await
            }
            AppearanceRequestKind::Revert => {
                shared::execute(
                    &mut self.desktop,
                    &self.settings,
                    shared::Change::Revert(owner),
                )
                .await
            }
            AppearanceRequestKind::TabTitle(mode) => self.client.set_tab_title_mode(mode).await,
        };
        let _ = request
            .reply
            .send(result.map_err(|error| format!("{error:#}")));
    }

    /// Stops answering a dropped appearance editor and reverts the preview it held.
    async fn release_appearance_editor(&mut self, _renderer: &ShellRenderer) -> anyhow::Result<()> {
        self.appearance = None;
        if self.desktop.state().preview_owner != Some(*self.editor_owner.as_ref()) {
            return Ok(());
        }
        shared::execute(
            &mut self.desktop,
            &self.settings,
            shared::Change::Revert(self.editor_owner),
        )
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
        }
    }

    /// Opens an agent's session as the palette opens a session outside the profile, here and
    /// now; answers and task reads run in the background, since an answer may wait on another
    /// host.
    async fn answer_agent_panel(
        &mut self,
        request: AgentRequest,
        renderer: &ShellRenderer,
        commands: &mpsc::Sender<ShellCommand>,
    ) -> anyhow::Result<()> {
        match request.kind {
            AgentRequestKind::Open(session) => {
                let result = open_available_desktop_session::execute(
                    session,
                    &mut self.desktop,
                    &self.client,
                    renderer,
                )
                .await;
                let outcome = match result {
                    Ok(()) => AgentOutcome::Done,
                    Err(error) => AgentOutcome::Failed(format!("{error:#}")),
                };
                renderer
                    .notify(ShellCommand::Agent(AgentReply {
                        id: request.id,
                        outcome,
                    }))
                    .await;
            }
            AgentRequestKind::Answer(answer) => {
                tokio::spawn(agents::answer(
                    self.access.clone(),
                    request.id,
                    answer,
                    commands.clone(),
                ));
            }
            AgentRequestKind::Task(task) => {
                tokio::spawn(agents::task(
                    self.access.clone(),
                    request.id,
                    task,
                    commands.clone(),
                ));
            }
            AgentRequestKind::Reveal { app, link } => {
                tokio::spawn(agents::reveal(
                    self.access.clone(),
                    request.id,
                    app,
                    link,
                    commands.clone(),
                ));
            }
        }
        Ok(())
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

    async fn select_profile(&mut self, profile: String) -> anyhow::Result<()> {
        let profile_id = select_desktop_profile::execute(
            SelectDesktopProfile {
                requested: Some(profile),
                remembered: None,
            },
            &self.client,
        )
        .await?;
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
                open_desktop_session::execute(session, &mut self.desktop, &self.client, renderer)
                    .await,
            ),
            PaletteRequestKind::OpenAvailable(session) => done(
                open_available_desktop_session::execute(
                    session,
                    &mut self.desktop,
                    &self.client,
                    renderer,
                )
                .await,
            ),
            PaletteRequestKind::Kill(session) => done(
                kill_desktop_session::execute(session, &mut self.desktop, &self.client, renderer)
                    .await,
            ),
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

    fn report(&mut self, result: anyhow::Result<()>) {
        if let Err(error) = result {
            self.desktop.report_error(&error);
        }
    }
}

/// What the window, settings pickers, and the appearance editor last learned of the desktop.
#[derive(Default)]
struct Published {
    status: Option<DesktopStatus>,
    catalog: Option<TerminalCatalog>,
    state: Option<State>,
}

/// What the desktop waits on: the window's events, `None` once it dropped their sender, the
/// server's updates, settings pickers' requests, the appearance editor's requests, `None` once
/// it is dropped, and the time to read the shared appearance again.
enum Input {
    Window(Option<ShellEvent>),
    Server(ServerUpdate),
    Request(DesktopRequest),
    Editor(Option<AppearanceRequest>),
    SharedAppearanceChanged,
    PreviewLiveness,
}

/// The window's events, the server's updates, and when to read the shared appearance again.
struct InputSources {
    events: mpsc::UnboundedReceiver<ShellEvent>,
    updates: mpsc::Receiver<ServerUpdate>,
    shared_appearance: SharedAppearanceWatch,
    preview_liveness: tokio::time::Interval,
}

/// Follows the selected profile's saved tabs, the activity of the sessions the window shows,
/// and every agent, for the Agents panel.
fn follow(
    access: &ServerAccess,
    subscription: watch::Receiver<DesktopSubscription>,
    activity: watch::Receiver<TerminalActivitySubscriptions>,
    updates: mpsc::Sender<ServerUpdate>,
) -> JoinHandle<()> {
    let interests = Interests {
        subscription: Some(subscription),
        activity,
        agents: true,
        usage: true,
        app_items: true,
    };
    tokio::spawn(follow_server_updates(access.clone(), interests, updates))
}

/// Lets the streams close once the desktop stopped listening, abandoning them after
/// [`UPDATES_STOP_TIMEOUT`].
async fn stop_following(mut follower: JoinHandle<()>) {
    if tokio::time::timeout(UPDATES_STOP_TIMEOUT, &mut follower)
        .await
        .is_err()
    {
        follower.abort();
    }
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

fn preview_liveness_timer() -> tokio::time::Interval {
    let mut timer = tokio::time::interval(PREVIEW_LIVENESS_INTERVAL);
    timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    timer
}

fn replace_if_changed<T: PartialEq>(sender: &watch::Sender<T>, next: T) {
    sender.send_if_modified(|current| {
        let changed = *current != next;
        if changed {
            *current = next;
        }
        changed
    });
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
        offline_hosts: state
            .offline_hosts
            .iter()
            .filter_map(|offline| RemoteHost::try_new(offline.host.clone()).ok())
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::{TerminalTabTitleMode, ghostty::Appearance};
    use mimux_wire::ghostty::{Catalog, OfflineHost, ProfileEntry};

    use super::*;

    #[test]
    fn status_names_the_selected_profile_and_offline_hosts() {
        let profile = |id: i64, name: &str| ProfileEntry {
            id,
            name: name.to_owned(),
            color: String::new(),
        };
        let state = State {
            schema_version: 1,
            profile: 2,
            catalog: Catalog {
                profiles: vec![profile(1, "Work"), profile(2, "Phone")],
                sessions: Vec::new(),
            },
            tabs: Vec::new(),
            stopped: Vec::new(),
            connected: true,
            message: "Synced".to_owned(),
            appearance: Appearance::default(),
            inherited: InheritedAppearance {
                font: None,
                font_size_points: 12,
                theme: None,
                padding_pixels: 2,
                opacity_percent: 100,
                shader_names: Vec::new(),
                animate: true,
                shader_fps: mimux_models::ghostty::config::ShaderFrameRate::default(),
            },
            previewing: false,
            preview_owner: None,
            tab_title_mode: TerminalTabTitleMode::default(),
            remote_tabs: Vec::new(),
            remote_stopped: Vec::new(),
            offline_hosts: vec![OfflineHost {
                host: "notebook".to_owned(),
                reason: "host unreachable".to_owned(),
            }],
        };

        let status = desktop_status(&state);

        assert_eq!(status.profiles.len(), 2);
        assert_eq!(status.profile_name(), Some("Phone"));
        assert!(status.connected);
        assert_eq!(status.message, "Synced");
        assert_eq!(
            status.offline_hosts,
            [RemoteHost::try_new("notebook".to_owned()).unwrap()]
        );
    }
}
