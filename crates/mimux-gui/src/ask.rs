//! The Ask task: keeps the Ask window's conversations, a Claude Code session outside every project
//! for each project the user summoned Ask from and a plain one, and shows the one a summon calls
//! for as the window's only tab, driving its window shell as the quake task drives the quake's.
//!
//! It remembers each conversation's session in `gui/<port>/ask.json`, keeping those still running.
//! A summon picks the conversation of the viewed tab's project, or the plain one, writes what the
//! user viewed as that conversation's context pointer in `gui/<port>/ask/`, starts the
//! conversation when no session of its runs, after reading its settings and writing the
//! [Ask home](home), and shows it. A conversation whose session ended is forgotten, so the next
//! summon starts a fresh one.

pub mod home;
mod sessions;

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::Context as _;
use mimux_application::ghostty::{
    DesktopEvent,
    ports::{
        DesktopClient as _, DesktopRenderer as _, NativeSessionTab, NativeTabCloseReason,
        NativeTabUpdate,
    },
    require_persistent_sessions,
};
use mimux_client::local_server::ask::{AskSettingsReadError, read_ask_settings};
use mimux_models::{
    HostSession, ProjectPath, ScratchSessionBase, SessionName, TerminalTabTitleMode,
    ask::{AskConversation, AskLaunchCommand, AskLauncher, AskSettings},
    connections::ConfiguredServerPort,
    terminal_activity::TerminalActivitySubscriptions,
};
use mimux_wire::ask::{AskContextPointer, AskContextProject};
use tokio::{
    sync::{mpsc, watch},
    time::Instant,
};

use self::{
    home::AskHomeOverrides,
    sessions::{AskSessions, AskSessionsFile},
};
use crate::{
    atomic_write::write_if_changed,
    controller::{
        PublishedOnce, ServerConnection, ServerFollower, close_pickers, focus_session,
        replace_if_changed, session_tab_key,
    },
    desktop::{
        client::{RpcDesktopClient, ScratchCommandError, SessionStartError},
        renderer::ShellRenderer,
        server_updates::{AgentsInterest, Interests, ServerUpdate},
        uploads,
    },
    port_directory,
    server_access::ServerAccess,
    summon_context::SummonTab,
    window_shell::{DesktopStatus, ShellCommand, ShellEvent},
};

/// What the window's header says while a conversation it started has not reported its agent.
pub const ASK_STARTING_ACTIVITY: &str = "Starting Claude Code…";
/// Bounds how long the header says the conversation is starting when its agent never reports,
/// as with a Claude home whose hooks do not report to Mimux.
const ASK_STARTING_DURATION_MAX: Duration = Duration::from_secs(15);

/// What the Ask task needs from the composition root.
pub struct AskOptions {
    pub access: ServerAccess,
    /// The window's client, which its appearance editor shares.
    pub client: RpcDesktopClient,
    pub port: ConfiguredServerPort,
    /// Mimux's configuration file. Beside it the task keeps its state under `gui/<port>/`
    /// and reads the Ask home's overrides from `ask-overrides/`.
    pub configuration: PathBuf,
    /// The conversations' working directory, which the task writes the persona and settings into.
    pub home: PathBuf,
}

/// A connected Ask task with its restored conversations, ready to drive its window.
pub struct AskTask {
    access: ServerAccess,
    client: RpcDesktopClient,
    /// Mimux's configuration file, read before starting a conversation.
    configuration: PathBuf,
    home: ProjectPath,
    overrides: AskHomeOverrides,
    /// Where each conversation's context pointer lives, named after its scratch session base.
    pointers: PathBuf,
    /// Where each summon's timings accumulate across the window's launches.
    summons: PathBuf,
    saved: AskSessionsFile,
    sessions: AskSessions,
    shown: Option<ShownConversation>,
    local_sessions: Vec<SessionName>,
    connection: ServerConnection,
    /// Why the `[ask]` settings are invalid, as last read, which the window names while the
    /// connection names nothing.
    settings_error: Option<String>,
    /// The conversation this task started whose agent has not reported yet.
    starting: Option<StartingConversation>,
    /// Why the last conversation this task started ended before its agent reported, until the
    /// next summon.
    launch_failure: Option<String>,
    published: PublishedOnce<DesktopStatus>,
    /// The shared tab title setting, which the window's appearance editor follows from here.
    tab_title_mode: watch::Sender<TerminalTabTitleMode>,
}

/// A conversation's session whose agent has not reported yet, until `deadline`.
struct StartingConversation {
    session: SessionName,
    launcher: AskLauncher,
    deadline: Instant,
}

/// The conversation the window shows: its session on this machine and its label, which titles
/// its tab.
struct ShownConversation {
    session: HostSession,
    label: String,
}

impl AskTask {
    /// Connects, checks the terminal lifecycle, and keeps the saved conversations whose sessions
    /// still run. Invalid settings leave the window to say why no conversation starts.
    pub async fn start(options: AskOptions) -> anyhow::Result<Self> {
        let AskOptions {
            access,
            client,
            port,
            configuration,
            home,
        } = options;
        let home = ProjectPath::try_new(std::path::absolute(&home)?)?;
        let overrides = AskHomeOverrides::from_configuration_path(&configuration);
        let pointers = std::path::absolute(port_directory::path(&configuration, port).join("ask"))?;
        let summons = port_directory::path(&configuration, port).join(SUMMONS_FILE);
        require_persistent_sessions::execute((), &client).await?;
        let saved = AskSessionsFile::new(&configuration, port);
        let local_sessions = client.local_sessions().await?;
        let sessions = saved
            .load()?
            .into_iter()
            .filter(|(_, session)| local_sessions.contains(session))
            .collect();
        let settings_error = read_ask_settings(&configuration)
            .err()
            .map(|error| error.to_string());
        let task = Self {
            access,
            client,
            configuration,
            home,
            overrides,
            pointers,
            summons,
            saved,
            sessions,
            shown: None,
            local_sessions,
            connection: ServerConnection::new(String::new()),
            settings_error,
            starting: None,
            launch_failure: None,
            published: PublishedOnce::default(),
            tab_title_mode: watch::Sender::new(TerminalTabTitleMode::default()),
        };
        task.save()?;
        Ok(task)
    }

    /// The shared tab title setting as the task follows it.
    #[must_use]
    pub fn tab_title_modes(&self) -> watch::Receiver<TerminalTabTitleMode> {
        self.tab_title_mode.subscribe()
    }

    /// Runs until the window reports [`ShellEvent::WindowClosing`] or drops its event sender,
    /// leaving every conversation running. `commands` reaches the window shell on the GTK main
    /// thread.
    pub async fn run(
        mut self,
        commands: mpsc::Sender<ShellCommand>,
        mut events: mpsc::UnboundedReceiver<ShellEvent>,
    ) -> anyhow::Result<()> {
        let upload_commands = commands.clone();
        let renderer = ShellRenderer::new(commands);
        let mut viewed: Option<HostSession> = None;
        let (activity, activity_interest) = watch::channel(activity_subscriptions(None));
        let mut follower = ServerFollower::spawn(
            self.access.clone(),
            Interests {
                subscription: None,
                activity: activity_interest,
                agents: AgentsInterest::Agents,
                usage: false,
                app_items: false,
                branches: false,
                catalog: None,
            },
        );
        // The Ask window shows no picker.
        let closed = close_pickers(&renderer).await;
        self.report(closed);
        loop {
            self.publish_status(&renderer).await;
            let input = tokio::select! {
                event = events.recv() => Input::Window(event),
                Some(update) = follower.next() => Input::Server(update),
                () = self.connection.retry_due() => Input::RetryReconnect,
                () = starting_deadline(self.starting.as_ref()) => Input::StartingExpired,
            };
            if let Input::Window(Some(event)) = &input {
                self.connection.clear_failure_for(event);
            }
            let result = match input {
                Input::Window(None | Some(ShellEvent::WindowClosing)) => break,
                Input::Window(Some(ShellEvent::Viewed(session))) => {
                    viewed = session;
                    Ok(())
                }
                Input::Window(Some(ShellEvent::Upload(request))) => {
                    uploads::answer(&self.access, request, &upload_commands);
                    Ok(())
                }
                Input::Window(Some(event)) => self.answer_window(event, &renderer).await,
                Input::Server(update) => {
                    self.follow(update).await;
                    Ok(())
                }
                Input::RetryReconnect => {
                    self.reconnect().await;
                    Ok(())
                }
                Input::StartingExpired => {
                    eprintln!("Claude Code reported no agent while starting; stopped waiting");
                    self.starting = None;
                    Ok(())
                }
            };
            self.report(result);
            replace_if_changed(&activity, activity_subscriptions(viewed.as_ref()));
        }
        follower.stop().await;
        Ok(())
    }

    async fn answer_window(
        &mut self,
        event: ShellEvent,
        renderer: &ShellRenderer,
    ) -> anyhow::Result<()> {
        match event {
            ShellEvent::Summon(tab) => self.summon(tab.as_ref(), renderer).await,
            ShellEvent::Closed {
                session, reason, ..
            } => self.closed(session, reason, renderer).await,
            ShellEvent::Open(open) => self.reopen(&open.session, renderer).await,
            // The Ask window has no tab row, palette, session list, profile, Agents panel, or task
            // picker; the run loop answers the rest.
            ShellEvent::NewTab
            | ShellEvent::MoveTabs(_)
            | ShellEvent::StartScratch { .. }
            | ShellEvent::StartProjectShell { .. }
            | ShellEvent::OpenProjectSession { .. }
            | ShellEvent::Kill(_)
            | ShellEvent::RefreshSessions
            | ShellEvent::TryRemoteHosts
            | ShellEvent::WakeHost(_)
            | ShellEvent::SelectProfile(_)
            | ShellEvent::SummarizeProfiles
            | ShellEvent::Palette(_)
            | ShellEvent::Agent(_)
            | ShellEvent::Upload(_)
            | ShellEvent::TaskPicker(_)
            | ShellEvent::CatalogEditor(_)
            | ShellEvent::Viewed(_)
            | ShellEvent::BranchesOpened
            | ShellEvent::WindowClosing => Ok(()),
        }
    }

    /// Shows the conversation of `viewed`'s project, or the plain one, after pointing it at what
    /// the user viewed, starting it when no session of its runs.
    async fn summon(
        &mut self,
        viewed: Option<&SummonTab>,
        renderer: &ShellRenderer,
    ) -> anyhow::Result<()> {
        let summoned = Instant::now();
        let (conversation, local_sessions) =
            tokio::join!(self.conversation(viewed), self.client.local_sessions());
        let conversation = conversation?;
        self.local_sessions = local_sessions?;
        let looked_up = summoned.elapsed();
        let base = conversation.scratch_session_base();
        let pointer = self.pointers.join(format!("{base}.json"));
        let context = serde_json::to_vec(&context_pointer(&conversation, viewed))?;
        write_if_changed(&pointer, &context)
            .with_context(|| format!("writing `{}`", pointer.display()))?;
        let settings = self.read_settings();
        self.forget_ended()?;
        self.launch_failure = None;
        let starting = Instant::now();
        let (session, started) = match self.sessions.get(&base) {
            Some(session) => (session.clone(), false),
            None => (
                self.start_conversation(&conversation, &settings?, base, &pointer)
                    .await?,
                true,
            ),
        };
        let start = starting.elapsed();
        let session = HostSession::local(session);
        // A conversation that ended just before this summon can still hold a tab under the new
        // session's name, whose ended terminal would cover the new conversation.
        let replaced = started.then(|| session_tab_key(&session));
        self.shown = Some(ShownConversation {
            session,
            label: conversation.label(),
        });
        let showing = Instant::now();
        self.reconcile(renderer, replaced.as_deref()).await?;
        self.focus_shown(renderer).await?;
        let timings = SummonTimings {
            label: conversation.label(),
            total: summoned.elapsed(),
            lookups: looked_up,
            started,
            start,
            tab: showing.elapsed(),
        };
        eprintln!("{}", timings.message());
        if let Err(error) = append_summon(&self.summons, &timings.row(std::time::SystemTime::now()))
        {
            eprintln!(
                "recording the summon in `{}` failed: {error}",
                self.summons.display()
            );
        }
        Ok(())
    }

    /// The conversation of `viewed`'s project, or the plain one when the user viewed no tab of a
    /// project.
    async fn conversation(&self, viewed: Option<&SummonTab>) -> anyhow::Result<AskConversation> {
        let Some(project) = viewed.and_then(|tab| tab.project.as_ref()) else {
            return Ok(AskConversation::Plain);
        };
        let project = self
            .client
            .project(project)
            .await
            .with_context(|| format!("reading the project {project} in view"))?;
        Ok(AskConversation::Project {
            id: project.id().clone(),
            mux_session_name: project.mux_session_name().clone(),
            name: project.display_name().clone(),
            path: project.path().clone(),
        })
    }

    /// Reads the `[ask]` settings, so a changed or corrected one applies without a restart.
    fn read_settings(&mut self) -> Result<AskSettings, AskSettingsReadError> {
        let settings = read_ask_settings(&self.configuration);
        self.settings_error = settings.as_ref().err().map(ToString::to_string);
        settings
    }

    /// Starts `conversation` with `settings` in a new session in the Ask home, whose hook reads
    /// `pointer`, and remembers it under `base`, starting until its agent reports. It writes the
    /// home first, so a deleted home recovers without a restart, and ends a session the server
    /// started without typing the conversation's launch line into it.
    async fn start_conversation(
        &mut self,
        conversation: &AskConversation,
        settings: &AskSettings,
        base: ScratchSessionBase,
        pointer: &Path,
    ) -> anyhow::Result<SessionName> {
        home::write(self.home.as_path(), &self.overrides)
            .with_context(|| format!("writing the Ask home `{}`", self.home))?;
        let command = AskLaunchCommand::try_new(conversation, settings, pointer)?;
        let started = self
            .client
            .start_scratch_session_with_command(&base, &self.home, &command.into_command_line())
            .await;
        let session = match started {
            Ok(session) => session,
            Err(ScratchCommandError::Untyped { session, source }) => {
                let error = SessionStartError::new(source, None);
                let ended = self
                    .client
                    .delete_session(&HostSession::local(session.clone()))
                    .await;
                return Err(match ended {
                    Ok(()) => error.into(),
                    Err(kill) => anyhow::anyhow!(
                        "{error}; ending the session {session} it left failed: {kill:#}"
                    ),
                });
            }
            Err(ScratchCommandError::Failed(error)) => return Err(error),
        };
        self.sessions.insert(base, session.clone());
        self.local_sessions.push(session.clone());
        self.starting = Some(StartingConversation {
            session: session.clone(),
            launcher: settings.launcher.clone(),
            deadline: Instant::now() + ASK_STARTING_DURATION_MAX,
        });
        self.save()?;
        Ok(session)
    }

    /// A terminal that stopped while its session runs leaves its tab to say why; a conversation
    /// whose session ended is forgotten, and its tab closes.
    async fn closed(
        &mut self,
        session: HostSession,
        reason: NativeTabCloseReason,
        renderer: &ShellRenderer,
    ) -> anyhow::Result<()> {
        match reason {
            NativeTabCloseReason::Controller => return Ok(()),
            // The window offers no close, but a closed conversation stays closed until summoned.
            NativeTabCloseReason::User => {
                if self
                    .shown
                    .as_ref()
                    .is_some_and(|shown| shown.session == session)
                {
                    self.shown = None;
                }
            }
            NativeTabCloseReason::Detached => {}
        }
        self.refresh_local_sessions().await?;
        self.forget_ended()?;
        // The window minimizes as its conversation leaves unless it already says why.
        self.publish_status(renderer).await;
        self.reconcile(renderer, None).await
    }

    /// Reopens a stopped conversation's tab: a fresh tab attaches its session again.
    async fn reopen(
        &mut self,
        session: &HostSession,
        renderer: &ShellRenderer,
    ) -> anyhow::Result<()> {
        self.refresh_local_sessions().await?;
        self.forget_ended()?;
        self.reconcile(renderer, Some(&session_tab_key(session)))
            .await?;
        self.focus_shown(renderer).await
    }

    /// Forgets the conversations whose sessions this machine no longer runs.
    fn forget_ended(&mut self) -> anyhow::Result<()> {
        let local_sessions = &self.local_sessions;
        let count = self.sessions.len();
        self.sessions
            .retain(|_, session| local_sessions.contains(session));
        if self
            .shown
            .as_ref()
            .is_some_and(|shown| !local_sessions.contains(shown.session.name()))
        {
            self.shown = None;
        }
        if let Some(ended) = self
            .starting
            .take_if(|starting| !local_sessions.contains(&starting.session))
        {
            self.launch_failure = launcher_missing_failure(&ended.launcher);
        }
        if self.sessions.len() == count {
            return Ok(());
        }
        self.save()
    }

    /// Matches the window's session tab to the shown conversation, titled with its label. A tab
    /// keyed `replaced` gives way to a fresh one in the same update, so the window does not show
    /// an empty page, and minimize for it, in between.
    async fn reconcile(
        &self,
        renderer: &ShellRenderer,
        replaced: Option<&str>,
    ) -> anyhow::Result<()> {
        let inventory = renderer.tabs().await?;
        let expected = self
            .shown
            .as_ref()
            .map(|shown| (session_tab_key(&shown.session), shown));
        let close: Vec<u64> = inventory
            .iter()
            .filter(|tab| {
                tab.session.is_some()
                    && (replaced == Some(tab.key.as_str())
                        || expected.as_ref().is_none_or(|(key, _)| &tab.key != key))
            })
            .map(|tab| tab.id)
            .collect();
        let existing = expected.as_ref().and_then(|(key, _)| {
            inventory
                .iter()
                .find(|tab| &tab.key == key && !close.contains(&tab.id))
        });
        let create: Vec<NativeSessionTab> = match (&expected, existing) {
            (Some((key, shown)), None) => vec![NativeSessionTab {
                key: key.clone(),
                session: shown.session.clone(),
                title: shown.label.clone(),
                project: None,
            }],
            _ => Vec::new(),
        };
        if !close.is_empty() || !create.is_empty() {
            renderer
                .update_tabs(&NativeTabUpdate {
                    close,
                    create,
                    order: expected.iter().map(|(key, _)| key.clone()).collect(),
                })
                .await?;
        }
        if let (Some((_, shown)), Some(tab)) = (&expected, existing)
            && tab.title != shown.label
        {
            renderer.set_tab_title(tab.id, &shown.label).await?;
        }
        Ok(())
    }

    async fn focus_shown(&self, renderer: &ShellRenderer) -> anyhow::Result<()> {
        match &self.shown {
            Some(shown) => focus_session(renderer, &shown.session).await,
            None => Ok(()),
        }
    }

    async fn follow(&mut self, update: ServerUpdate) {
        match update {
            ServerUpdate::Desktop(DesktopEvent::Disconnected { message, .. }) => {
                self.connection.lost(message);
            }
            ServerUpdate::Desktop(event) => {
                if !self.connection.connected() {
                    self.reconnect().await;
                }
                if let DesktopEvent::TabTitleMode(mode) = event {
                    replace_if_changed(&self.tab_title_mode, mode);
                }
            }
            ServerUpdate::Agents(snapshot) => {
                if self.starting.as_ref().is_some_and(|starting| {
                    snapshot
                        .local
                        .as_slice()
                        .iter()
                        .any(|agent| agent.session == starting.session)
                }) {
                    self.starting = None;
                }
            }
            // The window shows no tab row, so neither titles nor attention mark anything.
            ServerUpdate::Activity(_)
            | ServerUpdate::AgentThreads(_)
            | ServerUpdate::Usage(_)
            | ServerUpdate::AppItems(_)
            | ServerUpdate::AppNames(_)
            | ServerUpdate::Branches(_)
            | ServerUpdate::CatalogChanged => {}
        }
    }

    /// Reconnects the task's requests and reads this machine's sessions again; a failure is named
    /// and retried.
    async fn reconnect(&mut self) {
        let reconnected = async {
            self.client.reconnect().await?;
            self.refresh_local_sessions().await
        }
        .await;
        self.connection.reconnected(reconnected);
    }

    async fn refresh_local_sessions(&mut self) -> anyhow::Result<()> {
        self.local_sessions = self.client.local_sessions().await?;
        Ok(())
    }

    fn save(&self) -> anyhow::Result<()> {
        self.saved.save(&self.sessions)
    }

    fn report(&mut self, result: anyhow::Result<()>) {
        if let Err(error) = result {
            tracing::warn!(error = format!("{error:#}"), "the Ask request failed");
            self.connection.report(&error);
        }
    }

    async fn publish_status(&mut self, renderer: &ShellRenderer) {
        let status = self.status();
        self.published
            .notify(renderer, &status, ShellCommand::Status)
            .await;
    }

    fn status(&self) -> DesktopStatus {
        let message = self.connection.message();
        DesktopStatus {
            connected: self.connection.connected(),
            message: match self
                .settings_error
                .as_ref()
                .or(self.launch_failure.as_ref())
            {
                Some(failure) if message.is_empty() => failure.clone(),
                _ => message.to_owned(),
            },
            activity: self
                .starting
                .as_ref()
                .filter(|starting| {
                    self.shown
                        .as_ref()
                        .is_some_and(|shown| shown.session.name() == &starting.session)
                })
                .map_or_else(String::new, |_| ASK_STARTING_ACTIVITY.to_owned()),
            ..DesktopStatus::default()
        }
    }
}

/// Why a conversation ended before its agent reported, when `launcher` is not installed. The
/// conversation's shell can have programs on its `PATH` that this process lacks, so a launcher
/// missing here counts only once its conversation ended.
fn launcher_missing_failure(launcher: &AskLauncher) -> Option<String> {
    if gtk4::glib::find_program_in_path(launcher.as_str()).is_some() {
        return None;
    }
    Some(format!(
        "Ask needs Claude Code. Install it so `{}` is on your PATH, then open Ask again.",
        launcher.as_str()
    ))
}

/// What the Ask task waits on: the window's events, `None` once it dropped their sender, the
/// server's updates, the next try of a failed reconnect, and the end of the wait for a starting
/// conversation's agent.
enum Input {
    Window(Option<ShellEvent>),
    Server(ServerUpdate),
    RetryReconnect,
    StartingExpired,
}

/// Waits until `starting`'s deadline passes, or forever while no conversation starts.
async fn starting_deadline(starting: Option<&StartingConversation>) {
    if let Some(starting) = starting {
        tokio::time::sleep_until(starting.deadline).await;
    } else {
        std::future::pending::<()>().await;
    }
}

/// What the user viewed when they summoned `conversation`: its project, and the session the tab
/// showed.
fn context_pointer(
    conversation: &AskConversation,
    viewed: Option<&SummonTab>,
) -> AskContextPointer {
    AskContextPointer {
        project: match conversation {
            AskConversation::Plain => None,
            AskConversation::Project { id, name, path, .. } => Some(AskContextProject {
                id: id.clone(),
                name: name.clone(),
                path: path.clone(),
            }),
        },
        host: viewed.and_then(|tab| tab.session.host().cloned()),
        viewed_session: viewed.map(|tab| tab.session.name().clone()),
    }
}

/// The shown conversation's session, which the server counts as viewed while the window shows
/// it.
fn activity_subscriptions(viewed: Option<&HostSession>) -> TerminalActivitySubscriptions {
    TerminalActivitySubscriptions::from_sessions(viewed, viewed)
}

/// The summon log beside the window's own log, which a relaunch keeps.
const SUMMONS_FILE: &str = "ask-summons.tsv";
/// Past this size the summon log starts over, keeping the previous one as `<name>.1`.
const SUMMONS_BYTES_MAX: u64 = 1 << 20;

/// How long one summon took: finding the conversation and the sessions, starting or reusing its
/// session, and showing its tab.
struct SummonTimings {
    label: String,
    total: Duration,
    lookups: Duration,
    started: bool,
    start: Duration,
    tab: Duration,
}

impl SummonTimings {
    fn message(&self) -> String {
        format!(
            "summoned {} in {} ms: lookups {} ms, {} {} ms, tab {} ms",
            self.label,
            self.total.as_millis(),
            self.lookups.as_millis(),
            self.start_kind(),
            self.start.as_millis(),
            self.tab.as_millis(),
        )
    }

    /// A line of the summon log: seconds since the Unix epoch, the conversation, and the
    /// timings in milliseconds, separated by tabs.
    fn row(&self, at: std::time::SystemTime) -> String {
        let seconds = at
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_secs());
        format!(
            "{seconds}\t{}\t{}\t{}\t{}\t{}\t{}\n",
            self.label.replace(['\t', '\n'], " "),
            self.total.as_millis(),
            self.lookups.as_millis(),
            self.start_kind(),
            self.start.as_millis(),
            self.tab.as_millis(),
        )
    }

    const fn start_kind(&self) -> &'static str {
        if self.started { "start" } else { "reuse" }
    }
}

/// Appends `row` to the summon log at `path`, first moving a log that reached
/// [`SUMMONS_BYTES_MAX`] to `<name>.1`.
fn append_summon(path: &Path, row: &str) -> std::io::Result<()> {
    if std::fs::metadata(path).is_ok_and(|metadata| metadata.len() >= SUMMONS_BYTES_MAX) {
        let mut previous = path.as_os_str().to_owned();
        previous.push(".1");
        std::fs::rename(path, previous)?;
    }
    let mut log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    std::io::Write::write_all(&mut log, row.as_bytes())
}

#[cfg(test)]
mod summon_log_tests {
    use super::*;

    fn timings(label: &str) -> SummonTimings {
        SummonTimings {
            label: label.to_owned(),
            total: Duration::from_millis(1840),
            lookups: Duration::from_millis(12),
            started: true,
            start: Duration::from_millis(1790),
            tab: Duration::from_millis(38),
        }
    }

    #[test]
    fn a_row_holds_the_time_and_each_timing_in_milliseconds() {
        let at = std::time::UNIX_EPOCH + Duration::from_secs(1_795_000_000);
        assert_eq!(
            timings("invented\tproject").row(at),
            "1795000000\tinvented project\t1840\t12\tstart\t1790\t38\n"
        );
    }

    #[test]
    fn summons_accumulate_and_a_full_log_starts_over() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join(SUMMONS_FILE);
        append_summon(&path, "first\n").unwrap();
        append_summon(&path, "second\n").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "first\nsecond\n");
        std::fs::write(
            &path,
            vec![b'x'; usize::try_from(SUMMONS_BYTES_MAX).unwrap()],
        )
        .unwrap();
        append_summon(&path, "third\n").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "third\n");
        assert!(directory.path().join(format!("{SUMMONS_FILE}.1")).exists());
    }
}
