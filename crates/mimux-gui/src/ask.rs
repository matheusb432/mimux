//! The Ask task: keeps the Ask window's conversations, a Claude Code session outside every project
//! for each project the user summoned Ask from and a plain one, and shows the one a summon calls
//! for as the window's only tab, driving its window shell as the quake task drives the quake's.
//!
//! It remembers each conversation's session in `gui/<port>/ask.json`, keeping those still running.
//! A summon picks the conversation of the viewed tab's project, or the plain one, writes what the
//! user viewed as that conversation's context pointer in `gui/<port>/ask/`, starts the
//! conversation when no session of its runs, after reading the model and writing the
//! [Ask home](home), and shows it. A conversation whose session ended is forgotten, so the next
//! summon starts a fresh one.

pub mod home;
mod sessions;

use std::path::{Path, PathBuf};

use anyhow::Context as _;
use mimux_application::ghostty::{
    DesktopEvent,
    ports::{
        DesktopClient as _, DesktopRenderer as _, NativeSessionTab, NativeTabCloseReason,
        NativeTabUpdate,
    },
    require_tmux,
};
use mimux_client::local_server::ask::{AskModelReadError, read_ask_model};
use mimux_models::{
    HostSession, ProjectPath, ScratchSessionBase, SessionName,
    ask::{AskConversation, AskLaunchCommand, AskModel},
    connections::ConfiguredServerPort,
    terminal_activity::TerminalActivitySubscriptions,
};
use mimux_wire::ask::{AskContextPointer, AskContextProject};
use tokio::sync::{mpsc, watch};

use self::sessions::{AskSessions, AskSessionsFile};
use crate::{
    atomic_write::write_if_changed,
    controller::{
        PublishedOnce, ServerConnection, ServerFollower, SessionTabKeys, close_pickers,
        focus_session, replace_if_changed,
    },
    desktop::{
        client::{RpcDesktopClient, ScratchCommandError},
        renderer::ShellRenderer,
        server_updates::{AgentsInterest, Interests, ServerUpdate},
        uploads,
    },
    port_directory,
    server_access::ServerAccess,
    summon_context::SummonTab,
    window_shell::{DesktopStatus, ShellCommand, ShellEvent},
};

const TAB_KEYS: SessionTabKeys = SessionTabKeys::new("ask:");

/// What the Ask task needs from the composition root.
pub struct AskOptions {
    pub access: ServerAccess,
    pub port: ConfiguredServerPort,
    /// Mimux's configuration file, which names the conversations' model; the task keeps its
    /// state beside it under `gui/<port>/`.
    pub configuration: PathBuf,
    /// The conversations' working directory, which the task writes the persona and settings into.
    pub home: PathBuf,
}

/// A connected Ask task with its restored conversations, ready to drive its window.
pub struct AskTask {
    access: ServerAccess,
    client: RpcDesktopClient,
    /// Mimux's configuration file, which names the conversations' model.
    configuration: PathBuf,
    home: ProjectPath,
    /// Where each conversation's context pointer lives, named after its scratch session base.
    pointers: PathBuf,
    saved: AskSessionsFile,
    sessions: AskSessions,
    shown: Option<ShownConversation>,
    local_sessions: Vec<SessionName>,
    connection: ServerConnection,
    /// Why the configured model is invalid, as last read, which the window names while the
    /// connection names nothing.
    model_error: Option<String>,
}

/// The conversation the window shows: its session on this machine and its label, which titles
/// its tab.
struct ShownConversation {
    session: HostSession,
    label: String,
}

impl AskTask {
    /// Connects, checks the terminal lifecycle, and keeps the saved conversations whose sessions
    /// still run. An invalid model leaves the window to say why no conversation starts.
    pub async fn start(options: AskOptions) -> anyhow::Result<Self> {
        let AskOptions {
            access,
            port,
            configuration,
            home,
        } = options;
        let home = ProjectPath::try_new(std::path::absolute(&home)?)?;
        let pointers = std::path::absolute(port_directory::path(&configuration, port).join("ask"))?;
        let client = RpcDesktopClient::connect(access.clone())
            .await
            .with_context(|| format!("connecting to the Mimux server on port {port}"))?;
        require_tmux::execute((), &client).await?;
        let saved = AskSessionsFile::new(&configuration, port);
        let local_sessions = client.local_sessions().await?;
        let sessions = saved
            .load()?
            .into_iter()
            .filter(|(_, session)| local_sessions.contains(session))
            .collect();
        let model_error = read_ask_model(&configuration)
            .err()
            .map(|error| error.to_string());
        let task = Self {
            access,
            client,
            configuration,
            home,
            pointers,
            saved,
            sessions,
            shown: None,
            local_sessions,
            connection: ServerConnection::new(String::new()),
            model_error,
        };
        task.save()?;
        Ok(task)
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
                agents: AgentsInterest::None,
                usage: false,
                app_items: false,
            },
        );
        // The Ask window shows no picker.
        let closed = close_pickers(&renderer, TAB_KEYS).await;
        self.report(closed);
        let mut status = PublishedOnce::default();
        loop {
            status
                .notify(&renderer, &self.status(), ShellCommand::Status)
                .await;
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
            ShellEvent::Closed { key, reason } => self.closed(&key, reason, renderer).await,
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
            | ShellEvent::SelectProfile(_)
            | ShellEvent::SummarizeProfiles
            | ShellEvent::Palette(_)
            | ShellEvent::Agent(_)
            | ShellEvent::Upload(_)
            | ShellEvent::TaskPicker(_)
            | ShellEvent::Viewed(_)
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
        let conversation = self.conversation(viewed).await?;
        let base = conversation.scratch_session_base();
        let pointer = self.pointers.join(format!("{base}.json"));
        let context = serde_json::to_vec(&context_pointer(&conversation, viewed))?;
        write_if_changed(&pointer, &context)
            .with_context(|| format!("writing `{}`", pointer.display()))?;
        let model = self.read_model();
        self.refresh_local_sessions().await?;
        self.forget_ended()?;
        let (session, started) = match self.sessions.get(&base) {
            Some(session) => (session.clone(), false),
            None => (
                self.start_conversation(&conversation, &model?, base, &pointer)
                    .await?,
                true,
            ),
        };
        let session = HostSession::local(session);
        // A conversation that ended just before this summon can still hold a tab under the new
        // session's name, whose ended terminal would cover the new conversation.
        let replaced = started.then(|| TAB_KEYS.key(&session));
        self.shown = Some(ShownConversation {
            session,
            label: conversation.label(),
        });
        self.reconcile(renderer, replaced.as_deref()).await?;
        self.focus_shown(renderer).await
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

    /// Reads the configured model, so a corrected setting applies without a restart.
    fn read_model(&mut self) -> Result<AskModel, AskModelReadError> {
        let model = read_ask_model(&self.configuration);
        self.model_error = model.as_ref().err().map(ToString::to_string);
        model
    }

    /// Starts `conversation` with `model` in a new session in the Ask home, whose hook reads
    /// `pointer`, and remembers it under `base`. It writes the home first, so a deleted home
    /// recovers without a restart, and ends a session the server started without typing the
    /// conversation's launch line into it.
    async fn start_conversation(
        &mut self,
        conversation: &AskConversation,
        model: &AskModel,
        base: ScratchSessionBase,
        pointer: &Path,
    ) -> anyhow::Result<SessionName> {
        home::write(self.home.as_path())
            .with_context(|| format!("writing the Ask home `{}`", self.home))?;
        let command = AskLaunchCommand::try_new(conversation, model, pointer)?;
        let starting = format!("starting the conversation {}", conversation.label());
        let started = self
            .client
            .start_scratch_session_with_command(&base, &self.home, &command.into_command_line())
            .await;
        let session = match started {
            Ok(session) => session,
            Err(ScratchCommandError::Untyped { session, source }) => {
                let error = anyhow::Error::new(source).context(starting);
                let ended = self
                    .client
                    .delete_session(&HostSession::local(session.clone()))
                    .await;
                return Err(match ended {
                    Ok(()) => error,
                    Err(kill) => anyhow::anyhow!(
                        "{error:#}; ending the session {session} it left failed: {kill:#}"
                    ),
                });
            }
            Err(ScratchCommandError::Failed(error)) => return Err(error.context(starting)),
        };
        self.sessions.insert(base, session.clone());
        self.local_sessions.push(session.clone());
        self.save()?;
        Ok(session)
    }

    /// A terminal that stopped while its session runs leaves its tab to say why; a conversation
    /// whose session ended is forgotten, and its tab closes.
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
        self.reconcile(renderer, Some(&TAB_KEYS.key(session)))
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
            .map(|shown| (TAB_KEYS.key(&shown.session), shown));
        let close: Vec<u64> = inventory
            .iter()
            .filter(|tab| {
                TAB_KEYS.is_session(&tab.key)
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
            Some(shown) => focus_session(renderer, TAB_KEYS, &shown.session).await,
            None => Ok(()),
        }
    }

    async fn follow(&mut self, update: ServerUpdate) {
        match update {
            ServerUpdate::Desktop(DesktopEvent::Disconnected { message, .. }) => {
                self.connection.lost(message);
            }
            ServerUpdate::Desktop(_) if !self.connection.connected() => {
                self.reconnect().await;
            }
            // The window shows no tab row, so neither titles nor attention mark anything.
            ServerUpdate::Desktop(_)
            | ServerUpdate::Activity(_)
            | ServerUpdate::Agents(_)
            | ServerUpdate::AgentThreads(_)
            | ServerUpdate::Usage(_)
            | ServerUpdate::AppItems(_)
            | ServerUpdate::AppNames(_) => {}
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

    fn status(&self) -> DesktopStatus {
        let message = self.connection.message();
        DesktopStatus {
            connected: self.connection.connected(),
            message: match &self.model_error {
                Some(model_error) if message.is_empty() => model_error.clone(),
                _ => message.to_owned(),
            },
            ..DesktopStatus::default()
        }
    }
}

/// What the Ask task waits on: the window's events, `None` once it dropped their sender, the
/// server's updates, and the next try of a failed reconnect.
enum Input {
    Window(Option<ShellEvent>),
    Server(ServerUpdate),
    RetryReconnect,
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
