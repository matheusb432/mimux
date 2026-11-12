//! Starts Claude Code or Codex in a session, through `pwf session` for pwf tasks, or resumes a
//! conversation, then waits a bounded time for the agent to report.

use std::{fmt::Write as _, path::Path, time::Duration};

use mimux_client::{MimuxClient, RpcError, RpcErrorKind, host_request};
use mimux_models::{
    RemoteHost, SessionName,
    agents::{
        AgentConversationId, AgentHarness, AgentStatus, AgentTaskId, AgentTaskIds, AgentThreadKey,
        AgentsSnapshot, RemoteHostAgentsObservation,
    },
    claude_usage::{ClaudeAccountUsage, ClaudeUsageSnapshot},
    task_session::{
        AgentAccountName, AgentChoice, AgentModelName, AgentPrompt, TaskSession,
        TaskSessionChoices, TaskSessionEffort, TaskSessionSnippetId, TaskSessionTasks,
    },
    terminal::{TerminalCaptureLineCount, TerminalCommandLine, shell_word, shell_words},
    terminal_activity::TerminalPaneId,
};
use mimux_wire::pb::{self, ErrorReason};
use schemars::JsonSchema;
use serde::Deserialize;
use tokio::time::Instant;

use crate::{
    ToolError, agent_find,
    connection::{AgentsWatch, Feeds, Server},
    pane_target::PaneTarget,
    session_read::{self, Captured},
    session_run::{self, NewSession, Place, RunTarget, Tab},
    vocabulary,
};

/// Counted from the start of the call, so the call ends well within Codex's default 60-second
/// tool timeout.
const WAIT_SECONDS_DEFAULT: u32 = 30;
/// With [`AFTER_TYPING_STEP_WAIT_MAX`] for the tab and the screen, keeps the call under Codex's
/// default 60-second tool timeout.
const WAIT_SECONDS_MAX: u32 = 45;
/// Bounds each request after typing that the wait does not cover: saving the tab and reading
/// the screen.
const AFTER_TYPING_STEP_WAIT_MAX: Duration = Duration::from_secs(5);
/// The lines of the pane's end shown when the agent reports nothing in time.
const SCREEN_LINES: u32 = 15;

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct Parameters {
    /// New session of this project; defaults to the tasks' pwf code, else scratch.
    project: Option<String>,
    /// Running session idle at a POSIX shell.
    session: Option<String>,
    host: Option<String>,
    /// Absolute directory for a new session.
    directory: Option<String>,
    /// claude or codex, with :ACCOUNT optional; defaults to claude, or pwf's for tasks.
    agent: Option<String>,
    /// Comma-separated pwf task IDs to start via `pwf session`.
    tasks: Option<String>,
    /// With tasks: use their Git worktree.
    worktree: Option<bool>,
    /// First prompt, on one line.
    prompt: Option<String>,
    model: Option<String>,
    /// With tasks: low|medium|high|xhigh|max.
    effort: Option<String>,
    /// A conversation to resume instead.
    resume: Option<String>,
    /// Seconds to await its report, up to 45; defaults to 30.
    wait: Option<u32>,
    /// Save a new project session as a mimux-gui tab; defaults to true.
    tab: Option<bool>,
}

/// One dispatch, decoded from the parameters.
struct Dispatch {
    kind: DispatchKind,
    wait: Duration,
    tab: bool,
}

enum DispatchKind {
    Start {
        target: RunTarget,
        /// Whether the target is the project the tasks' pwf code names, rather than one the call
        /// named.
        project_implied: bool,
        launch: Launch,
    },
    Resume {
        host: Option<RemoteHost>,
        thread: AgentThreadKey,
    },
}

/// What a start types into the session's shell.
enum Launch {
    /// `pwf session`, which claims the tasks and starts the agent inline.
    Tasks(TaskSession),
    /// The harness's own command.
    Direct(DirectStart),
}

struct DirectStart {
    harness: AgentHarness,
    /// One of the accounts this machine's usage feed lists.
    account: Option<AgentAccountName>,
    prompt: Option<AgentPrompt>,
    model: Option<AgentModelName>,
}

/// What a direct start sets in the harness's environment for its account, through `env`.
#[derive(Debug, PartialEq)]
enum AccountEnvironment {
    /// The variable that points the harness at the account's home.
    Home {
        variable: &'static str,
        home: String,
    },
    /// Claude's default home, which Claude Code reads only while `CLAUDE_CONFIG_DIR` is unset,
    /// so a value the session inherited is removed.
    ClaudeDefaultHome,
}

impl TryFrom<Parameters> for Dispatch {
    type Error = ToolError;

    fn try_from(parameters: Parameters) -> Result<Self, Self::Error> {
        let wait = match parameters.wait.unwrap_or(WAIT_SECONDS_DEFAULT) {
            seconds @ 0..=WAIT_SECONDS_MAX => Duration::from_secs(seconds.into()),
            _ => {
                return Err(ToolError::InvalidInput(format!(
                    "wait is 0 to {WAIT_SECONDS_MAX} seconds"
                )));
            }
        };
        let host = parameters
            .host
            .as_deref()
            .map(vocabulary::parse_host)
            .transpose()?;
        let options = Options {
            agent: parameters.agent.as_deref().map(parse_agent).transpose()?,
            prompt: parameters
                .prompt
                .map(AgentPrompt::try_new)
                .transpose()
                .map_err(invalid_input)?,
            model: parameters
                .model
                .map(AgentModelName::try_new)
                .transpose()
                .map_err(invalid_input)?,
            effort: parameters
                .effort
                .as_deref()
                .map(str::parse::<TaskSessionEffort>)
                .transpose()
                .map_err(invalid_input)?,
            worktree: parameters.worktree.unwrap_or(false),
        };
        let place = PlaceParameters {
            project: parameters.project,
            session: parameters.session,
            directory: parameters.directory,
        };
        let kind = match (parameters.resume, parameters.tasks) {
            (Some(_), Some(_)) => {
                return Err(ToolError::InvalidInput(
                    "give tasks or resume, not both".to_owned(),
                ));
            }
            (Some(conversation), None) => resume(conversation, host, &place, options)?,
            (None, Some(tasks)) => start_tasks(&tasks, host, place, options)?,
            (None, None) => start_direct(host, place, options)?,
        };
        Ok(Self {
            kind,
            wait,
            tab: parameters.tab.unwrap_or(true),
        })
    }
}

/// What the call says to start, decoded, before its kind decides which apply.
struct Options {
    agent: Option<AgentChoice>,
    prompt: Option<AgentPrompt>,
    model: Option<AgentModelName>,
    effort: Option<TaskSessionEffort>,
    worktree: bool,
}

/// Where the call says to start, before its kind decides the default.
struct PlaceParameters {
    project: Option<String>,
    session: Option<String>,
    directory: Option<String>,
}

impl PlaceParameters {
    const fn is_named(&self) -> bool {
        self.project.is_some() || self.session.is_some() || self.directory.is_some()
    }

    /// Whether the call leaves the session to its kind's default.
    const fn is_default(&self) -> bool {
        self.project.is_none() && self.session.is_none()
    }

    /// A new session of the project, the running session, or else a new `default` session.
    fn decode(
        self,
        default: impl FnOnce() -> Result<NewSession, ToolError>,
    ) -> Result<Place, ToolError> {
        match (self.project, self.session) {
            (Some(project), None) => session_run::new_place(
                NewSession::Project(session_run::parse_project(&project)?),
                self.directory,
            ),
            (None, Some(session)) => {
                session_run::existing_place(&session, self.directory.as_deref())
            }
            (None, None) => session_run::new_place(default()?, self.directory),
            (Some(_), Some(_)) => Err(ToolError::InvalidInput(
                "give project or session, not both".to_owned(),
            )),
        }
    }
}

fn resume(
    conversation: String,
    host: Option<RemoteHost>,
    place: &PlaceParameters,
    options: Options,
) -> Result<DispatchKind, ToolError> {
    let invalid = |message: &str| Err(ToolError::InvalidInput(message.to_owned()));
    let Options {
        agent,
        prompt,
        model,
        effort,
        worktree,
    } = options;
    if place.is_named() || prompt.is_some() || model.is_some() || effort.is_some() || worktree {
        return invalid("resume takes only agent, host, wait, and tab; mimux picks the session");
    }
    let harness = match agent {
        Some(AgentChoice {
            account: Some(_), ..
        }) => return invalid("resume runs under the thread's own account; drop the account"),
        Some(agent) => agent.harness,
        None => AgentHarness::ClaudeCode,
    };
    Ok(DispatchKind::Resume {
        host,
        thread: AgentThreadKey {
            harness,
            conversation: AgentConversationId::try_new(conversation)
                .map_err(|error| ToolError::InvalidInput(error.to_string()))?,
        },
    })
}

fn start_tasks(
    tasks: &str,
    host: Option<RemoteHost>,
    place: PlaceParameters,
    options: Options,
) -> Result<DispatchKind, ToolError> {
    let tasks = parse_tasks(tasks)?;
    let project_implied = place.is_default();
    let place = place.decode(|| Ok(NewSession::Project(tasks.project_code().clone())))?;
    let snippets = if options.worktree {
        vec![TaskSessionSnippetId::worktree()]
    } else {
        Vec::new()
    };
    Ok(DispatchKind::Start {
        target: RunTarget { host, place },
        project_implied,
        launch: Launch::Tasks(TaskSession {
            tasks,
            choices: TaskSessionChoices {
                agent: options.agent,
                snippets,
                prompt: options.prompt,
                model: options.model,
                effort: options.effort,
            },
        }),
    })
}

fn start_direct(
    host: Option<RemoteHost>,
    place: PlaceParameters,
    options: Options,
) -> Result<DispatchKind, ToolError> {
    if options.worktree || options.effort.is_some() {
        return Err(ToolError::InvalidInput(
            "worktree and effort need tasks".to_owned(),
        ));
    }
    let (harness, account) = options
        .agent
        .map_or((AgentHarness::ClaudeCode, None), |agent| {
            (agent.harness, agent.account)
        });
    if account.is_some() && host.is_some() {
        return Err(ToolError::Refused(
            "mimux knows only this box's accounts; dispatch tasks, whose account pwf resolves \
             on the host, or drop the account"
                .to_owned(),
        ));
    }
    Ok(DispatchKind::Start {
        target: RunTarget {
            place: place.decode(|| {
                session_run::parse_scratch(harness.command()).map(NewSession::Scratch)
            })?,
            host,
        },
        project_implied: false,
        launch: Launch::Direct(DirectStart {
            harness,
            account,
            prompt: options.prompt,
            model: options.model,
        }),
    })
}

fn parse_agent(raw: &str) -> Result<AgentChoice, ToolError> {
    let (harness, account) = match raw.split_once(':') {
        Some((harness, account)) => (harness, Some(parse_account(account)?)),
        None => (raw, None),
    };
    let harness = match harness {
        "claude" => AgentHarness::ClaudeCode,
        "codex" => AgentHarness::Codex,
        _ => {
            return Err(ToolError::InvalidInput(format!(
                "agent {raw:?} is not claude or codex, optionally with :ACCOUNT"
            )));
        }
    };
    Ok(AgentChoice { harness, account })
}

fn parse_account(raw: &str) -> Result<AgentAccountName, ToolError> {
    AgentAccountName::try_new(raw.to_owned()).map_err(|_| {
        ToolError::InvalidInput(format!(
            "{raw:?} is not an account name: letters, digits, '-', and '_'"
        ))
    })
}

/// Reads `MUX-0367,MUX-0368`, the IDs of one pwf project.
fn parse_tasks(raw: &str) -> Result<TaskSessionTasks, ToolError> {
    let invalid = || ToolError::InvalidInput(format!("{raw:?} is not comma-separated task IDs"));
    let ids = raw
        .split(',')
        .map(|id| AgentTaskId::try_new(id.trim().to_owned()).map_err(|_| invalid()))
        .collect::<Result<Vec<_>, _>>()?;
    let ids = AgentTaskIds::try_new(ids).map_err(invalid_input)?;
    TaskSessionTasks::try_new(ids).map_err(invalid_input)
}

/// Arguments a model value refused, in its error's words.
fn invalid_input(error: impl std::error::Error) -> ToolError {
    ToolError::InvalidInput(error.to_string())
}

impl Launch {
    /// The command line typed into the shell, through `env` when an account sets the harness's
    /// environment.
    fn command_line(
        &self,
        environment: Option<&AccountEnvironment>,
    ) -> Result<TerminalCommandLine, ToolError> {
        let mut line = String::new();
        match environment {
            None => {}
            Some(AccountEnvironment::Home { variable, home }) => {
                let _ = write!(line, "env {variable}={} ", shell_word(home));
            }
            Some(AccountEnvironment::ClaudeDefaultHome) => {
                line.push_str("env -u CLAUDE_CONFIG_DIR ");
            }
        }
        line.push_str(&match self {
            Self::Tasks(session) => session.shell_line(),
            Self::Direct(start) => shell_words(&start.words()),
        });
        TerminalCommandLine::try_new(line)
            .map_err(|error| ToolError::InvalidInput(format!("{error}; shorten the prompt")))
    }
}

impl DirectStart {
    /// `claude` or `codex`, its model, then its first prompt after `--` when that starts with
    /// `-`.
    fn words(&self) -> Vec<String> {
        let mut words = vec![self.harness.command().to_owned()];
        if let Some(model) = &self.model {
            words.extend(["--model".to_owned(), model.as_str().to_owned()]);
        }
        if let Some(prompt) = &self.prompt {
            if prompt.as_str().starts_with('-') {
                words.push("--".to_owned());
            }
            words.push(prompt.as_str().to_owned());
        }
        words
    }
}

/// What selects the account `name` for `harness` among those the usage feed lists: its home,
/// or for Claude's default home under `home_directory`, an unset `CLAUDE_CONFIG_DIR`.
fn account_environment(
    accounts: &[ClaudeAccountUsage],
    harness: AgentHarness,
    name: &AgentAccountName,
    home_directory: Option<&Path>,
) -> Result<AccountEnvironment, ToolError> {
    let account = accounts
        .iter()
        .map(|usage| &usage.account)
        .find(|account| account.harness == harness && account.name.as_ref() == name.as_str())
        .ok_or_else(|| {
            let listed = accounts
                .iter()
                .filter(|usage| usage.account.harness == harness)
                .map(|usage| usage.account.name.to_string())
                .collect::<Vec<_>>();
            let listed = match listed.as_slice() {
                [] => "none".to_owned(),
                names => names.join(", "),
            };
            ToolError::Refused(format!(
                "mimux knows no {} account {}; it knows {listed}, and pwf resolves its own \
                 accounts for tasks",
                vocabulary::harness_name(harness),
                name
            ))
        })?;
    let home = account.home.as_ref();
    let variable = match harness {
        AgentHarness::ClaudeCode => {
            let default = home_directory.map(|directory| directory.join(".claude"));
            if default.is_some_and(|default| default == Path::new(home)) {
                return Ok(AccountEnvironment::ClaudeDefaultHome);
            }
            "CLAUDE_CONFIG_DIR"
        }
        AgentHarness::Codex => "CODEX_HOME",
    };
    Ok(AccountEnvironment::Home {
        variable,
        home: home.to_owned(),
    })
}

/// The agent a dispatch waits for.
enum Awaited {
    /// A new agent in the pane a command ran in, other than those listed there before.
    Started {
        session: SessionName,
        pane: TerminalPaneId,
        earlier: Vec<AgentConversationId>,
    },
    /// The resumed thread, back in the session it resumed in.
    Resumed {
        session: SessionName,
        conversation: AgentConversationId,
    },
}

impl Awaited {
    fn finds(&self, agent: &AgentStatus) -> bool {
        match self {
            Self::Started {
                session,
                pane,
                earlier,
            } => {
                &agent.session == session
                    && agent.pane == *pane
                    && !earlier.contains(&agent.thread.conversation)
            }
            Self::Resumed {
                session,
                conversation,
            } => &agent.session == session && &agent.thread.conversation == conversation,
        }
    }
}

/// The agents `snapshot` lists for this machine, or for `host`.
fn host_agents<'a>(snapshot: &'a AgentsSnapshot, host: Option<&RemoteHost>) -> &'a [AgentStatus] {
    match host {
        None => snapshot.local.as_slice(),
        Some(host) => snapshot
            .remote_hosts
            .iter()
            .find(|observed| &observed.host == host)
            .and_then(|observed| match &observed.observation {
                RemoteHostAgentsObservation::Observed(agents) => Some(agents.as_slice()),
                RemoteHostAgentsObservation::Pending
                | RemoteHostAgentsObservation::Unreachable(_) => None,
            })
            .unwrap_or_default(),
    }
}

/// How the wait ended.
enum Outcome {
    Reported(Box<AgentStatus>),
    /// Nothing reported; the end of the pane shows why, unless it could not be read.
    Silent {
        ended: WaitEnd,
        screen: Result<Captured, String>,
    },
}

/// Why the wait ended without a report.
enum WaitEnd {
    /// The call's wait passed.
    TimedOut { waited: Duration },
    /// The agents feed failed or closed first, for this reason.
    FeedLost(String),
}

/// What a dispatch did, as its result reports it.
struct Report {
    session: SessionName,
    host: Option<RemoteHost>,
    created: bool,
    tab: Option<Tab>,
    outcome: Outcome,
}

/// Dispatches within one wait counted from the call's start. Failures before the command is
/// typed fail the call, since a retry then starts nothing twice; once it is typed, the call
/// succeeds with the session and says why it saw no report.
pub(crate) async fn execute(server: &Server, parameters: Parameters) -> Result<String, ToolError> {
    let started = Instant::now();
    let dispatch = Dispatch::try_from(parameters)?;
    let deadline = started + dispatch.wait;
    let connection = server.connect().await?;
    let feeds = connection.feeds().await?;
    let report = dispatch_with(&connection.client, &feeds, dispatch, deadline).await;
    feeds.close().await;
    Ok(render(&report?))
}

async fn dispatch_with(
    client: &MimuxClient,
    feeds: &Feeds,
    dispatch: Dispatch,
    deadline: Instant,
) -> Result<Report, ToolError> {
    let Dispatch { kind, wait, tab } = dispatch;
    match kind {
        DispatchKind::Start {
            target,
            project_implied,
            launch,
        } => {
            let environment = launch_environment(feeds, &launch).await?;
            let command = launch.command_line(environment.as_ref())?;
            let host = target.host.clone();
            let mut watch = feeds.watch_agents(host.is_none()).await?;
            let before = watch.first().await?;
            let ran = session_run::run(client, &target, &command, false, true)
                .await
                .map_err(|error| refuse_implied_project(error, project_implied))?;
            let tab = if tab && session_run::starts_project_session(&target, &ran) {
                Some(bounded_tab(session_run::save_tab(client, host.as_ref(), &ran.session)).await)
            } else {
                None
            };
            let earlier = host_agents(&before, host.as_ref())
                .iter()
                .filter(|agent| agent.session == ran.session && agent.pane == ran.pane)
                .map(|agent| agent.thread.conversation.clone())
                .collect();
            let awaited = Awaited::Started {
                session: ran.session.clone(),
                pane: ran.pane,
                earlier,
            };
            let target = PaneTarget {
                session: ran.session.clone(),
                host: host.clone(),
                pane: Some(ran.pane),
            };
            let outcome = wait_for(client, &mut watch, &awaited, &target, wait, deadline).await;
            Ok(Report {
                session: ran.session,
                host,
                created: ran.created,
                tab,
                outcome,
            })
        }
        DispatchKind::Resume { host, thread } => {
            let mut watch = feeds.watch_agents(host.is_none()).await?;
            let harness = thread.harness;
            let resumed = client
                .agents()
                .resume_agent_thread(host_request(pb::ResumeAgentThreadRequest {
                    host: host.as_ref().map(ToString::to_string),
                    thread: Some(pb::AgentThreadKey::from(&thread)),
                }))
                .await
                .map_err(|status| resume_error(status, harness))?
                .into_inner();
            let is_project = resumed.kind() == pb::AgentResumedSessionKind::Project;
            let session = SessionName::try_new(resumed.session_name).map_err(|_| {
                ToolError::InvalidResponse {
                    what: "resume",
                    source: mimux_wire::DecodeModelError::InvalidField("session_name"),
                }
            })?;
            let tab = if tab && is_project {
                Some(bounded_tab(session_run::save_tab(client, host.as_ref(), &session)).await)
            } else {
                None
            };
            let awaited = Awaited::Resumed {
                session: session.clone(),
                conversation: thread.conversation,
            };
            let target = PaneTarget {
                session: session.clone(),
                host: host.clone(),
                pane: None,
            };
            let outcome = wait_for(client, &mut watch, &awaited, &target, wait, deadline).await;
            Ok(Report {
                session,
                host,
                created: true,
                tab,
                outcome,
            })
        }
    }
}

/// Refuses a start whose tasks' pwf code names no mimux project, which the call did not name.
fn refuse_implied_project(error: ToolError, project_implied: bool) -> ToolError {
    match error {
        ToolError::Rpc(error)
            if project_implied && error.reason() == Some(ErrorReason::ProjectNotFound) =>
        {
            let project = error
                .detail()
                .and_then(|detail| detail.project_id.as_deref())
                .unwrap_or("of their code");
            ToolError::Refused(format!(
                "no mimux project {project} matches the tasks' pwf project; pass project or \
                 session to say where they start"
            ))
        }
        error => error,
    }
}

/// A failed resume, which may have started the session when its answer did not arrive, and
/// which names Codex when a conversation the default harness does not know may be one.
fn resume_error(status: tonic::Status, harness: AgentHarness) -> ToolError {
    let error = RpcError::from(status);
    if error.kind() == RpcErrorKind::NotFound && harness == AgentHarness::ClaudeCode {
        return ToolError::Refused(format!(
            "{}; for a Codex conversation pass agent: codex, else check it with agent_find \
             closed=true",
            error.message()
        ));
    }
    session_run::typing_error(error)
}

/// Saves the tab within [`AFTER_TYPING_STEP_WAIT_MAX`], since the command already runs.
async fn bounded_tab(saving: impl Future<Output = Tab>) -> Tab {
    tokio::time::timeout(AFTER_TYPING_STEP_WAIT_MAX, saving)
        .await
        .unwrap_or_else(|_| {
            Tab::NotSaved(format!(
                "mimux-server did not answer within {}s",
                AFTER_TYPING_STEP_WAIT_MAX.as_secs()
            ))
        })
}

/// What a direct start with an account sets in the harness's environment.
async fn launch_environment(
    feeds: &Feeds,
    launch: &Launch,
) -> Result<Option<AccountEnvironment>, ToolError> {
    let Launch::Direct(DirectStart {
        harness,
        account: Some(account),
        ..
    }) = launch
    else {
        return Ok(None);
    };
    let usage = read_usage(feeds).await?;
    let home_directory = std::env::var_os("HOME").map(std::path::PathBuf::from);
    account_environment(
        &usage.accounts,
        *harness,
        account,
        home_directory.as_deref(),
    )
    .map(Some)
}

async fn read_usage(feeds: &Feeds) -> Result<ClaudeUsageSnapshot, ToolError> {
    let response = feeds
        .first::<pb::WatchUsageResponse>(
            "usage",
            pb::stream_open::Request::Usage(pb::WatchUsageRequest {}),
        )
        .await?;
    ClaudeUsageSnapshot::try_from(response).map_err(|source| ToolError::InvalidResponse {
        what: "usage",
        source,
    })
}

/// Waits until `deadline` for the awaited agent; when it passes or the feed stops first, reads
/// the end of `target`'s pane within [`AFTER_TYPING_STEP_WAIT_MAX`].
async fn wait_for(
    client: &MimuxClient,
    watch: &mut AgentsWatch,
    awaited: &Awaited,
    target: &PaneTarget,
    wait: Duration,
    deadline: Instant,
) -> Outcome {
    let ended = loop {
        let snapshot = match watch.next_before(deadline).await {
            Ok(Some(snapshot)) => snapshot,
            Ok(None) => break WaitEnd::TimedOut { waited: wait },
            Err(error) => break WaitEnd::FeedLost(error.to_string()),
        };
        let found = host_agents(&snapshot, target.host.as_ref())
            .iter()
            .find(|agent| awaited.finds(agent));
        if let Some(agent) = found {
            return Outcome::Reported(Box::new(agent.clone()));
        }
    };
    let lines = TerminalCaptureLineCount::try_new(SCREEN_LINES).ok();
    let screen = tokio::time::timeout(
        AFTER_TYPING_STEP_WAIT_MAX,
        session_read::capture(client, target, lines),
    )
    .await
    .map_or_else(
        |_| {
            Err(format!(
                "mimux-server did not answer within {}s",
                AFTER_TYPING_STEP_WAIT_MAX.as_secs()
            ))
        },
        |captured| captured.map_err(|error| error.to_string()),
    );
    Outcome::Silent { ended, screen }
}

fn render(report: &Report) -> String {
    let mut text = String::new();
    let pane = match &report.outcome {
        Outcome::Reported(agent) => Some(agent.pane),
        Outcome::Silent {
            screen: Ok(captured),
            ..
        } => Some(captured.pane),
        Outcome::Silent { screen: Err(_), .. } => None,
    };
    session_run::render_ran(
        &report.session,
        pane,
        report.created,
        report.tab.as_ref(),
        &mut text,
    );
    match &report.outcome {
        Outcome::Reported(agent) => {
            agent_find::render_agent(agent, report.host.as_ref(), false, &mut text);
        }
        Outcome::Silent { ended, screen } => {
            match ended {
                WaitEnd::TimedOut { waited } => {
                    let _ = writeln!(
                        text,
                        "agent: none reported within {}s; agent_find lists it once it does",
                        waited.as_secs()
                    );
                }
                WaitEnd::FeedLost(reason) => {
                    let _ = writeln!(
                        text,
                        "agent: not followed: {}; agent_find lists it once it reports",
                        vocabulary::reason_text(reason)
                    );
                }
            }
            match screen {
                Ok(captured) => session_read::render_text(captured, &mut text),
                Err(reason) => {
                    let _ = writeln!(
                        text,
                        "screen: unreadable: {}",
                        vocabulary::reason_text(reason)
                    );
                }
            }
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        agents::{AgentActivity, AgentStatuses, ClaudeHome},
        claude_usage::{ClaudeAccount, ClaudeAccountName, ClaudeUsage},
    };
    use serde_json::json;

    use super::*;
    use crate::fixtures;

    fn parameters(arguments: serde_json::Value) -> Parameters {
        serde_json::from_value(arguments).unwrap()
    }

    fn decoded(arguments: serde_json::Value) -> Result<Dispatch, ToolError> {
        Dispatch::try_from(parameters(arguments))
    }

    /// The command line a start types, through `env` when `environment` sets the account's.
    fn command(arguments: serde_json::Value, environment: Option<&AccountEnvironment>) -> String {
        match decoded(arguments) {
            Ok(Dispatch {
                kind: DispatchKind::Start { launch, .. },
                ..
            }) => launch
                .command_line(environment)
                .map_or_else(|error| error.to_string(), |line| line.as_ref().to_owned()),
            Ok(_) => "a resume".to_owned(),
            Err(error) => error.to_string(),
        }
    }

    #[test]
    fn tasks_dispatch_through_pwf_session_with_its_flags() {
        assert_eq!(
            command(json!({"project": "MUX", "tasks": "MUX-0367"}), None),
            "pwf session MUX-0367 -y"
        );
        assert_eq!(
            command(
                json!({
                    "session": "mux",
                    "tasks": "MUX-0367, MUX-0368",
                    "agent": "codex:work",
                    "worktree": true,
                    "prompt": "Start with the tests; don't push",
                    "model": "gpt-5.1",
                    "effort": "xhigh",
                }),
                None
            ),
            r"pwf session MUX-0367,MUX-0368 -y -a codex:work -w:w -p 'Start with the tests; don'\''t push' -m gpt-5.1 -e xhigh"
        );
        assert_eq!(
            command(
                json!({"session": "agents", "tasks": "MUX-1", "prompt": "-v first"}),
                None
            ),
            "pwf session MUX-1 -y '--push-prompt=-v first'"
        );
    }

    #[test]
    fn direct_starts_run_the_harness_through_env_for_an_account() {
        assert_eq!(command(json!({"session": "agents"}), None), "claude");
        assert_eq!(
            command(
                json!({"project": "MUX", "agent": "claude:alt", "prompt": "Review $PR", "model": "opus"}),
                Some(&AccountEnvironment::Home {
                    variable: "CLAUDE_CONFIG_DIR",
                    home: "/home/ana/.claude alt".to_owned(),
                })
            ),
            "env CLAUDE_CONFIG_DIR='/home/ana/.claude alt' claude --model opus 'Review $PR'"
        );
        assert_eq!(
            command(
                json!({"agent": "claude:main"}),
                Some(&AccountEnvironment::ClaudeDefaultHome)
            ),
            "env -u CLAUDE_CONFIG_DIR claude"
        );
        assert_eq!(
            command(
                json!({"session": "agents", "agent": "codex", "prompt": "--help me"}),
                None
            ),
            "codex -- '--help me'"
        );
    }

    /// The new session a start without a place takes: `scratch NAME` or `project ID`.
    fn new_session(arguments: serde_json::Value) -> String {
        match decoded(arguments) {
            Ok(Dispatch {
                kind:
                    DispatchKind::Start {
                        target:
                            RunTarget {
                                place: Place::New { session, .. },
                                ..
                            },
                        ..
                    },
                ..
            }) => match session {
                NewSession::Scratch(base) => format!("scratch {}", base.as_session_name()),
                NewSession::Project(project) => format!("project {project}"),
            },
            Ok(_) => "not a new session".to_owned(),
            Err(error) => error.to_string(),
        }
    }

    #[test]
    fn tasks_without_a_place_start_in_their_pwf_codes_project() {
        assert_eq!(
            new_session(json!({"tasks": "MUX-0367,MUX-0368"})),
            "project MUX"
        );
        assert_eq!(new_session(json!({"tasks": "pwf12"})), "project PWF");
        assert_eq!(
            new_session(json!({"tasks": "agentctl-1", "directory": "/src/agentctl"})),
            "project agentctl"
        );
        assert!(matches!(
            decoded(json!({"tasks": "MUX-1,MUX-2", "project": "PWF"})),
            Ok(Dispatch {
                kind: DispatchKind::Start {
                    project_implied: false,
                    ..
                },
                ..
            })
        ));
    }

    #[test]
    fn a_resume_that_finds_no_claude_conversation_points_to_codex() {
        let missing = || tonic::Status::not_found("no agent thread c-1 exists");

        assert!(matches!(
            resume_error(missing(), AgentHarness::ClaudeCode),
            ToolError::Refused(message) if message.contains("pass agent: codex")
        ));
        assert!(matches!(
            resume_error(missing(), AgentHarness::Codex),
            ToolError::Rpc(_)
        ));
        assert!(matches!(
            resume_error(
                tonic::Status::deadline_exceeded("timeout"),
                AgentHarness::ClaudeCode
            ),
            ToolError::RunUncertain(_)
        ));
    }

    #[test]
    fn starts_without_tasks_or_a_place_take_a_scratch_session_named_for_their_agent() {
        assert_eq!(new_session(json!({})), "scratch claude");
        assert_eq!(new_session(json!({"agent": "codex"})), "scratch codex");
    }

    #[test]
    fn an_implied_project_that_does_not_exist_is_refused_with_how_to_name_one() {
        use prost::Message as _;

        let missing = || {
            let detail = pb::ErrorDetail {
                reason: ErrorReason::ProjectNotFound.into(),
                project_id: Some("ZZZ".to_owned()),
                ..pb::ErrorDetail::default()
            };
            ToolError::Rpc(RpcError::from(tonic::Status::with_details(
                tonic::Code::NotFound,
                "no project ZZZ exists",
                detail.encode_to_vec().into(),
            )))
        };

        assert_eq!(
            refuse_implied_project(missing(), true).to_string(),
            "no mimux project ZZZ matches the tasks' pwf project; pass project or session to \
             say where they start"
        );
        assert!(matches!(
            refuse_implied_project(missing(), false),
            ToolError::Rpc(_)
        ));
    }

    #[test]
    fn the_wait_doc_states_the_bounds_decoding_applies() {
        assert!(fixtures::field_doc::<Parameters>("wait").contains(&format!(
            "up to {WAIT_SECONDS_MAX}; defaults to {WAIT_SECONDS_DEFAULT}."
        )));
    }

    #[test]
    fn dispatches_refuse_what_their_kind_cannot_use() {
        for arguments in [
            json!({"project": "MUX", "session": "mux"}),
            json!({"session": "mux", "directory": "/src"}),
            json!({"project": "MUX", "worktree": true}),
            json!({"project": "MUX", "effort": "high"}),
            json!({"project": "MUX", "tasks": "MUX-1", "effort": "huge"}),
            json!({"project": "MUX", "tasks": "MUX-1,MUX-1"}),
            json!({"project": "MUX", "tasks": "-y"}),
            json!({"project": "MUX", "tasks": "MUX-1,PWF-2"}),
            json!({"session": "mux", "tasks": "12"}),
            json!({"project": "MUX", "tasks": "MUX-1", "resume": "c-1"}),
            json!({"project": "MUX", "resume": "c-1"}),
            json!({"resume": "c-1", "agent": "claude:alt"}),
            json!({"project": "MUX", "agent": "gemini"}),
            json!({"project": "MUX", "agent": "claude:a b"}),
            json!({"project": "MUX", "prompt": "two\nlines"}),
            json!({"project": "MUX", "model": "--dangerously-skip-permissions"}),
            json!({"project": "MUX", "wait": 46}),
        ] {
            assert!(
                matches!(decoded(arguments.clone()), Err(ToolError::InvalidInput(_))),
                "{arguments}"
            );
        }
        assert!(matches!(
            decoded(json!({"project": "MUX", "host": "gus", "agent": "claude:alt"})),
            Err(ToolError::Refused(_))
        ));
        assert!(matches!(
            decoded(json!({"resume": "c-1", "agent": "codex", "host": "gus"})),
            Ok(Dispatch {
                kind: DispatchKind::Resume {
                    host: Some(_),
                    thread: AgentThreadKey {
                        harness: AgentHarness::Codex,
                        ..
                    },
                },
                ..
            })
        ));
        assert!(
            command(json!({"project": "MUX", "prompt": "x".repeat(5000)}), None)
                .ends_with("; shorten the prompt")
        );
    }

    fn account(name: &str, home: &str, harness: AgentHarness) -> ClaudeAccountUsage {
        ClaudeAccountUsage {
            account: ClaudeAccount {
                name: ClaudeAccountName::try_new(name.to_owned()).unwrap(),
                home: ClaudeHome::try_new(home.to_owned()).unwrap(),
                harness,
            },
            usage: ClaudeUsage::Pending,
        }
    }

    #[test]
    fn accounts_resolve_to_their_home_except_claudes_default() {
        let accounts = [
            account("main", "/home/ana/.claude", AgentHarness::ClaudeCode),
            account("alt", "/home/ana/.claude-alt", AgentHarness::ClaudeCode),
            account("work", "/home/ana/.codex-work", AgentHarness::Codex),
        ];
        let environment = |harness, name: &str| {
            account_environment(
                &accounts,
                harness,
                &AgentAccountName::try_new(name.to_owned()).unwrap(),
                Some(Path::new("/home/ana")),
            )
        };
        let home = |variable, home: &str| AccountEnvironment::Home {
            variable,
            home: home.to_owned(),
        };

        assert_eq!(
            environment(AgentHarness::ClaudeCode, "main").ok(),
            Some(AccountEnvironment::ClaudeDefaultHome)
        );
        assert_eq!(
            environment(AgentHarness::ClaudeCode, "alt").ok(),
            Some(home("CLAUDE_CONFIG_DIR", "/home/ana/.claude-alt"))
        );
        assert_eq!(
            environment(AgentHarness::Codex, "work").ok(),
            Some(home("CODEX_HOME", "/home/ana/.codex-work"))
        );
        assert!(matches!(
            environment(AgentHarness::Codex, "alt"),
            Err(ToolError::Refused(message)) if message.contains("it knows work,")
        ));
    }

    fn report(outcome: Outcome) -> Report {
        Report {
            session: SessionName::try_new("mux-1".to_owned()).unwrap(),
            host: None,
            created: true,
            tab: Some(Tab::Saved),
            outcome,
        }
    }

    #[test]
    fn a_reported_agent_follows_the_session_it_started_in() {
        let agent = fixtures::agent("c-9", "mux-1", 4, AgentActivity::Done(None));

        assert_eq!(
            render(&report(Outcome::Reported(Box::new(agent)))),
            "session: mux-1\npane: %4\ncreated: true\ntab: saved\n\
             c-9 claude done session=mux-1 pane=%4 revision=7\n"
        );
    }

    #[test]
    fn a_silent_agent_shows_the_end_of_its_pane() {
        let screen = || Captured {
            pane: TerminalPaneId::new(4),
            text: "$ pwf session MUX-1 -y\npwf: no task MUX-1\n".to_owned(),
            truncated: false,
        };

        assert_eq!(
            render(&report(Outcome::Silent {
                ended: WaitEnd::TimedOut {
                    waited: Duration::from_secs(30),
                },
                screen: Ok(screen()),
            })),
            "session: mux-1\npane: %4\ncreated: true\ntab: saved\n\
             agent: none reported within 30s; agent_find lists it once it does\n\n\
             $ pwf session MUX-1 -y\npwf: no task MUX-1\n"
        );
        assert!(
            render(&report(Outcome::Silent {
                ended: WaitEnd::TimedOut {
                    waited: Duration::ZERO,
                },
                screen: Err("session mux-1 is gone".to_owned()),
            }))
            .ends_with("within 0s; agent_find lists it once it does\nscreen: unreadable: session mux-1 is gone\n")
        );
        assert_eq!(
            render(&report(Outcome::Silent {
                ended: WaitEnd::FeedLost("the agents feed closed early".to_owned()),
                screen: Ok(screen()),
            })),
            "session: mux-1\npane: %4\ncreated: true\ntab: saved\n\
             agent: not followed: the agents feed closed early; agent_find lists it once it \
             reports\n\n\
             $ pwf session MUX-1 -y\npwf: no task MUX-1\n"
        );
    }

    #[test]
    fn a_start_awaits_a_new_agent_in_its_pane_and_a_resume_its_thread() {
        let snapshot = AgentsSnapshot {
            local: AgentStatuses::try_new(vec![
                fixtures::agent("c-old", "mux-1", 4, AgentActivity::Done(None)),
                fixtures::agent("c-new", "mux-1", 4, AgentActivity::Working),
                fixtures::agent("c-other", "mux-2", 5, AgentActivity::Working),
            ])
            .unwrap(),
            remote_hosts: Vec::new(),
        };
        let session = |name: &str| SessionName::try_new(name.to_owned()).unwrap();
        let conversation = |id: &str| AgentConversationId::try_new(id.to_owned()).unwrap();
        let found = |awaited: Awaited| {
            host_agents(&snapshot, None)
                .iter()
                .find(|agent| awaited.finds(agent))
                .map(|agent| agent.thread.conversation.to_string())
        };

        assert_eq!(
            found(Awaited::Started {
                session: session("mux-1"),
                pane: TerminalPaneId::new(4),
                earlier: vec![conversation("c-old")],
            })
            .as_deref(),
            Some("c-new")
        );
        assert_eq!(
            found(Awaited::Resumed {
                session: session("mux-2"),
                conversation: conversation("c-other"),
            })
            .as_deref(),
            Some("c-other")
        );
        assert_eq!(
            found(Awaited::Resumed {
                session: session("mux-1"),
                conversation: conversation("c-other"),
            }),
            None
        );
    }
}
