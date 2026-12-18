//! Reports Claude Code and Codex agents from their hooks, streams this machine's agents to the
//! hosts that observe it, and answers agents for them.

mod claude_session;
mod codex_client;
pub(crate) mod install;
mod quiet;
mod spool;
mod threads;
mod transcripts;
mod wait;

use std::{
    io::{Read as _, Seek as _},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use clap::{Args, Subcommand};
use mimux_client::{host_request, request};
use mimux_models::{
    agents::{
        AgentActivityRevision, AgentAnswer, AgentConversationId, AgentEvent, AgentHarness,
        AgentQuestionAnswers, AgentStatusLine, AgentStatuses, AgentThreadKey, AgentTime,
    },
    connections::ConfiguredServerPort,
};
use mimux_wire::{
    agents::{
        AgentAnswerRequest, AgentReportRequest,
        claude_hook::{self, ClaudeHookReport},
        codex_hook, follow_agents,
        session_environment::{self, AgentReportPanes, PaneVariables},
        watch_environment,
    },
    claude_usage::ClaudeUsageReport,
    pb,
};

use self::codex_client::{ClientEnvironment, ClientMatch};
use crate::{
    error::Error,
    output::{ExitCode, Outcome},
    rpc,
    stdio_frames::{self, ForwardEnd},
};

/// Bounds a report, so a stalled server cannot hold a hook.
const REPORT_DURATION_MAX: Duration = Duration::from_secs(3);
/// Far more than a status line's input, which is read whole for both of its reports.
const STATUS_LINE_INPUT_BYTES_MAX: u64 = 1024 * 1024;
/// How much of a Codex transcript's end is read for its newest token count, which Codex records
/// after every model response.
const CODEX_TRANSCRIPT_TAIL_BYTES_MAX: u64 = 1024 * 1024;
/// How much of Codex's session index's end is read for a conversation's title.
const CODEX_SESSION_INDEX_TAIL_BYTES_MAX: u64 = 64 * 1024;
const CODEX_DEFAULT_HOME_NAME: &str = ".codex";
const CODEX_SESSION_INDEX_FILE_NAME: &str = "session_index.jsonl";

#[derive(Debug, Args)]
pub(crate) struct Arguments {
    #[command(subcommand)]
    command: AgentsCommand,
}

#[derive(Debug, Subcommand)]
enum AgentsCommand {
    /// Report a Claude Code hook's or status line's input, or a Codex hook's, to the local
    /// server. Always exits successfully: while the server is down it spools the report for the
    /// server to replay, and outside tmux and herdr-core it reports only the status line's usage.
    Report {
        /// Read the status line's input instead of a hook's.
        #[arg(long)]
        status_line: bool,
        /// Read a Codex hook's input instead of Claude Code's.
        #[arg(long, conflicts_with = "status_line")]
        codex: bool,
    },
    /// Stream this machine's agents as length-prefixed protobuf snapshots until input closes,
    /// for the servers that observe this host over SSH, with this machine's thread rows for
    /// those that replicate them.
    #[command(hide = true)]
    Watch,
    /// Close a thread, this machine's or another host's, until it is active again.
    Close(threads::ThreadArguments),
    /// Reopen a thread, so it neither stays closed nor counts as closed a week after its last
    /// activity.
    Reopen(threads::ThreadArguments),
    /// Reconnect to every configured host now and pull the threads they changed.
    Sync,
    /// List the threads open or awaiting review on every host, and how each host syncs.
    Threads,
    /// List closed threads, latest first, with their directories and resume commands.
    History(threads::HistoryArguments),
    /// List, search, and show this machine's Claude Code and Codex transcripts, from the index
    /// the server keeps of every account home.
    Transcripts(transcripts::Arguments),
    /// Wait until an agent in one of the named sessions on this machine waits on you, is done,
    /// failed, or went silent, or its thread ends, or one of the sessions goes away, then print
    /// the sessions' agents as JSON.
    ///
    /// Returns at once when one already waits, is done, failed, or silent, unless `--seen` names
    /// it at its current revision and state. Each agent's `token` is what `--seen` takes. A
    /// session that went away has `running` false and its agents `ended`.
    ///
    /// Exits 0 when an agent settles, a thread the wait saw ends, or a session goes away, 3 when
    /// the timeout passes first, 5 when the server cannot be reached or ends the agent stream, as
    /// a server restart does, and 6 when this machine runs no session of one of the names as the
    /// wait starts.
    Wait(wait::WaitArguments),
    /// Tell whether no agent of this machine has been active for the given minutes, and print
    /// how many work and when the last was active as JSON.
    ///
    /// An agent is active while it works, when its activity last changed, and, once silent, when
    /// it last reported. Exits 0 when none has been active for the minutes, 3 when one works or
    /// was active since, and 5 when the server cannot be reached or does not send the agents in
    /// time, so a caller that acts only on 0 waits whenever Mimux cannot tell.
    Quiet(quiet::QuietArguments),
    /// Answer a waiting or failed agent on this machine, at the activity revision it was chosen
    /// for, as another host's Mimux relays an answer here. A refusal names its reason on stdout,
    /// as `ErrorReason`'s Protobuf name, for that host to report.
    #[command(hide = true)]
    Answer(AnswerArguments),
    /// Register the hooks that report a Claude Code and a Codex home's agents to mimux, and the
    /// mimux and pwf MCP servers for both, keeping every other setting.
    ///
    /// An entry that already runs the same command, such as one the user's own configuration
    /// wrote, counts as registered, so running it again changes nothing. A home that defaults to
    /// a directory that does not exist is skipped.
    Install(install::Arguments),
    /// Remove the hooks and MCP server entries that run mimux's report command, `mimux mcp`, or
    /// `pwf-mcp` from a Claude Code and a Codex home, whoever wrote them, keeping every other
    /// setting.
    Uninstall(install::Arguments),
}

#[derive(Debug, Args)]
struct AnswerArguments {
    #[arg(long, value_parser = parse_conversation)]
    conversation: AgentConversationId,
    /// Answer the Codex conversation of that ID rather than Claude Code's.
    #[arg(long)]
    codex: bool,
    /// The activity revision the answer was chosen for.
    #[arg(long)]
    revision: u64,
    #[command(flatten)]
    choice: AnswerChoice,
}

#[derive(Debug, Args)]
#[group(required = true, multiple = false)]
struct AnswerChoice {
    /// Allow a pending permission request once.
    #[arg(long)]
    allow: bool,
    /// Deny a pending permission request.
    #[arg(long)]
    deny: bool,
    /// Choose an option, counted from zero, of a single-select question.
    #[arg(long)]
    option: Option<u8>,
    /// Answer every question of the call, such as `1;0,2:Peas%2C%20early`: questions separated
    /// by `;`, options counted from zero separated by `,`, and a percent-encoded free answer
    /// after `:`.
    #[arg(long)]
    questions: Option<AgentQuestionAnswers>,
    /// Ask a failed turn to continue.
    #[arg(long)]
    retry: bool,
}

impl AnswerChoice {
    fn answer(self) -> AgentAnswer {
        match (self.allow, self.deny, self.option, self.questions) {
            (true, ..) => AgentAnswer::AllowOnce,
            (_, true, ..) => AgentAnswer::Deny,
            (_, _, Some(index), _) => AgentAnswer::Option(index),
            (.., Some(answers)) => AgentAnswer::Questions(answers),
            _ => AgentAnswer::Retry,
        }
    }
}

fn parse_conversation(value: &str) -> Result<AgentConversationId, String> {
    AgentConversationId::try_new(value.to_owned()).map_err(|error| error.to_string())
}

pub(crate) async fn run(
    port: ConfiguredServerPort,
    arguments: Arguments,
) -> Result<Outcome, Error> {
    match arguments.command {
        AgentsCommand::Report { status_line, codex } => {
            let observed_at = now();
            let reported = if codex {
                report_codex(port, observed_at).await
            } else {
                report(port, status_line, observed_at).await
            };
            if let Err(error) = reported {
                // Hooks must not fail the agent, so the reason only reaches the hook's log.
                return Ok(Outcome {
                    code: ExitCode::Success,
                    stdout: String::new(),
                    stderr: format!("mimux agents report: {error}\n"),
                });
            }
            Ok(Outcome::silent())
        }
        AgentsCommand::Watch => watch(port).await,
        AgentsCommand::Close(thread) => threads::close(port, thread).await,
        AgentsCommand::Reopen(thread) => threads::reopen(port, thread).await,
        AgentsCommand::Sync => threads::sync(port).await,
        AgentsCommand::Threads => threads::threads(port).await,
        AgentsCommand::History(arguments) => threads::history(port, arguments).await,
        AgentsCommand::Transcripts(arguments) => transcripts::run(port, arguments).await,
        AgentsCommand::Wait(arguments) => wait::wait(port, arguments).await,
        AgentsCommand::Quiet(arguments) => quiet::quiet(port, arguments).await,
        AgentsCommand::Install(arguments) => Ok(Outcome {
            code: ExitCode::Success,
            stdout: install::run(install::Direction::Install, arguments)?,
            stderr: String::new(),
        }),
        AgentsCommand::Uninstall(arguments) => Ok(Outcome {
            code: ExitCode::Success,
            stdout: install::run(install::Direction::Uninstall, arguments)?,
            stderr: String::new(),
        }),
        AgentsCommand::Answer(arguments) => {
            let client = rpc::connect(port).await?;
            let answer = AgentAnswerRequest {
                host: None,
                thread: AgentThreadKey {
                    harness: if arguments.codex {
                        AgentHarness::Codex
                    } else {
                        AgentHarness::ClaudeCode
                    },
                    conversation: arguments.conversation.clone(),
                },
                revision: AgentActivityRevision::new(arguments.revision),
                answer: arguments.choice.answer(),
            };
            let answered = client
                .agents()
                .answer_agent(host_request(pb::AnswerAgentRequest::from(&answer)))
                .await;
            Ok(answered.map_or_else(|status| answer_refusal(&status), |_| Outcome::silent()))
        }
    }
}

/// A refused answer's error, with the server's reason on stdout for the host that relays it.
fn answer_refusal(status: &tonic::Status) -> Outcome {
    let mut outcome = Outcome::from_error(&rpc::error(status));
    if let Some(reason) = mimux_client::RpcError::from_status(status).reason() {
        outcome.stdout = format!("{}\n", reason.as_str_name());
    }
    outcome
}

fn now() -> AgentTime {
    let micros = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_micros()).unwrap_or(i64::MAX)
        });
    AgentTime::from_unix_micros(micros)
}

/// The tmux pane and herdr-core terminal the agent runs in, from `TMUX` and `TMUX_PANE` and from
/// `HC_TERMINAL_SOCKET` and `HC_TERMINAL_ID`; `None` when it runs in neither.
fn report_panes(environment: &ClientEnvironment) -> Option<AgentReportPanes> {
    let panes = AgentReportPanes::from_variables(PaneVariables {
        tmux: environment.tmux.as_deref(),
        tmux_pane: environment.tmux_pane.as_deref(),
        hc_terminal_socket: environment.hc_terminal_socket.as_deref(),
        hc_terminal_id: environment.hc_terminal_id.as_deref(),
    });
    (!panes.is_empty()).then_some(panes)
}

fn pane_marks(environment: &ClientEnvironment) -> claude_session::PaneMarks {
    claude_session::PaneMarks {
        tmux_pane: environment.tmux_pane.clone(),
        hc_terminal_id: environment.hc_terminal_id.clone(),
    }
}

fn pwf_session_tasks(environment: &ClientEnvironment) -> mimux_models::agents::AgentTaskIds {
    environment
        .pwf_session
        .as_deref()
        .map_or_default(session_environment::pwf_session_tasks)
}

async fn report(
    port: ConfiguredServerPort,
    status_line: bool,
    observed_at: AgentTime,
) -> Result<(), Error> {
    let invalid = |error: claude_hook::ClaudeHookError| Error::InvalidInvocation(error.to_string());
    let environment = ClientEnvironment::current();
    let target = report_panes(&environment);
    let (decoded, usage) = if status_line {
        let mut input = Vec::new();
        std::io::stdin()
            .lock()
            .take(STATUS_LINE_INPUT_BYTES_MAX)
            .read_to_end(&mut input)
            .map_err(|error| Error::InvalidInvocation(error.to_string()))?;
        let decoded = match &target {
            Some(_) => claude_hook::decode_status_line(input.as_slice()).map_err(invalid)?,
            None => None,
        };
        let usage = claude_hook::decode_status_line_usage(input.as_slice()).map_err(invalid)?;
        (decoded, usage)
    } else {
        if target.is_none() {
            return Ok(());
        }
        (
            claude_hook::decode_hook(std::io::stdin().lock()).map_err(invalid)?,
            None,
        )
    };
    let claude_home = std::env::var("CLAUDE_CONFIG_DIR")
        .ok()
        .and_then(|directory| session_environment::claude_home(&directory));
    // A session nested in another one in the same pane, such as a `claude -p` an agent runs,
    // would take over the pane's agent.
    let own_pane = pane_marks(&environment);
    let decoded = decoded
        .filter(|report| !claude_session::runs_nested(report.conversation.as_ref(), &own_pane));
    let agent = target.zip(decoded).map(
        |(
            pane,
            ClaudeHookReport {
                conversation,
                working_directory,
                event,
            },
        )| AgentReportRequest {
            thread: AgentThreadKey {
                harness: AgentHarness::ClaudeCode,
                conversation,
            },
            pane,
            observed_at,
            tasks: pwf_session_tasks(&environment),
            claude_home: claude_home.clone(),
            working_directory,
            event,
        },
    );
    let usage = usage.map(|windows| ClaudeUsageReport {
        claude_home,
        windows,
        sampled_at: observed_at,
    });
    if agent.is_none() && usage.is_none() {
        return Ok(());
    }
    send_reports(port, agent.as_slice(), usage.as_ref()).await
}

/// Reports a Codex hook's event, then the context use and title Codex recorded for the
/// conversation, which only a known agent takes, so it follows the event that may register it.
/// The agent's pane and tasks are its client's, since Codex's daemon runs the hook.
async fn report_codex(port: ConfiguredServerPort, observed_at: AgentTime) -> Result<(), Error> {
    let hook = codex_hook::decode_hook(std::io::stdin().lock())
        .map_err(|error| Error::InvalidInvocation(error.to_string()))?;
    let Some(environment) = codex_client_environment(port, &hook).await else {
        return Ok(());
    };
    let Some(pane) = report_panes(&environment) else {
        return Ok(());
    };
    let measured = if matches!(hook.event, Some(AgentEvent::SessionEnded(_))) {
        AgentStatusLine::default()
    } else {
        codex_status(&hook)
    };
    let measured =
        (measured != AgentStatusLine::default()).then_some(AgentEvent::StatusMeasured(measured));
    let tasks = pwf_session_tasks(&environment);
    let reports: Vec<_> = hook
        .event
        .into_iter()
        .chain(measured)
        .map(|event| AgentReportRequest {
            thread: AgentThreadKey {
                harness: AgentHarness::Codex,
                conversation: hook.conversation.clone(),
            },
            pane: pane.clone(),
            observed_at,
            tasks: tasks.clone(),
            claude_home: None,
            working_directory: hook.working_directory.clone(),
            event,
        })
        .collect();
    if reports.is_empty() {
        return Ok(());
    }
    send_reports(port, &reports, None).await
}

/// Why the server did not take a report.
struct Undelivered {
    /// Whether the server is down or did not answer, so it takes the report from its spool.
    server_down: bool,
    error: Error,
}

impl From<Error> for Undelivered {
    fn from(error: Error) -> Self {
        Self {
            server_down: false,
            error,
        }
    }
}

/// Sends `reports` in order, and `usage` beside them, within [`REPORT_DURATION_MAX`]. The agent
/// reports a down or slow server did not take go to its spool, which it replays when it starts.
async fn send_reports(
    port: ConfiguredServerPort,
    reports: &[AgentReportRequest],
    usage: Option<&ClaudeUsageReport>,
) -> Result<(), Error> {
    let mut delivered = 0;
    let sent = tokio::time::timeout(REPORT_DURATION_MAX, async {
        let client = rpc::connect(port).await.map_err(|error| Undelivered {
            server_down: true,
            error,
        })?;
        let agents_reported = async {
            for report in reports {
                client
                    .agents()
                    .report_agent_event(request(pb::ReportAgentEventRequest::from(report)))
                    .await
                    .map_err(|status| Undelivered {
                        server_down: matches!(
                            status.code(),
                            tonic::Code::Unavailable
                                | tonic::Code::DeadlineExceeded
                                | tonic::Code::Cancelled
                        ),
                        error: rpc::error(&status),
                    })?;
                delivered += 1;
            }
            Ok::<_, Undelivered>(())
        };
        let usage_reported = async {
            let Some(usage) = usage else {
                return Ok(());
            };
            match client
                .usage()
                .report_claude_usage(request(pb::ReportClaudeUsageRequest::from(usage)))
                .await
            {
                // A server of the previous version keeps no usage.
                Err(status) if status.code() != tonic::Code::Unimplemented => {
                    Err(rpc::error(&status))
                }
                _ => Ok(()),
            }
        };
        let (agents_reported, usage_reported) = tokio::join!(agents_reported, usage_reported);
        agents_reported?;
        usage_reported.map_err(Undelivered::from)
    })
    .await
    .unwrap_or_else(|_| {
        Err(Undelivered {
            server_down: true,
            error: Error::Unavailable("the server did not take the report in time".to_owned()),
        })
    });
    match sent {
        Ok(()) => Ok(()),
        Err(undelivered) if undelivered.server_down && delivered < reports.len() => {
            let path = mimux_client::local_server::agent_report_spool_path()?;
            spool::append(&path, &reports[delivered..])
                .map_err(|error| Error::Unavailable(error.to_string()))
        }
        Err(undelivered) => Err(undelivered.error),
    }
}

/// This machine's agents, from the agents stream's first response, within
/// the caller's timeout.
async fn read_local_agents(
    port: ConfiguredServerPort,
    timeout: Duration,
) -> Result<AgentStatuses, Error> {
    let deadline = tokio::time::Instant::now() + timeout;
    let late = |_| Error::Unavailable("this machine's agents did not arrive in time".to_owned());
    let connection = tokio::time::timeout_at(deadline, async {
        let client = rpc::connect(port).await?;
        rpc::open_stream_connection(&client, port).await
    })
    .await
    .map_err(late)??;
    let response = tokio::time::timeout_at(deadline, async {
        let mut stream = connection
            .open(pb::stream_open::Request::Agents(pb::WatchAgentsRequest {
                local_only: true,
                ..pb::WatchAgentsRequest::default()
            }))
            .await
            .map_err(|error| rpc::stream_error(&error))?;
        stream
            .message::<pb::WatchAgentsResponse>()
            .await
            .map_err(|error| rpc::stream_error(&error))?
            .ok_or_else(|| Error::Unavailable("the server ended the agent stream".to_owned()))
    })
    .await
    .map_err(late)
    .flatten();
    connection.close().await;
    let snapshot = follow_agents(None, response?)
        .map_err(|error| Error::Unexpected(format!("Mimux sent invalid agents: {error}")))?;
    Ok(snapshot.local)
}

/// The environment of the client that shows the hook's conversation. A conversation without a
/// client it can tell apart reports nothing rather than land on another agent's pane, except its
/// end, which the server applies by conversation wherever it reports from.
async fn codex_client_environment(
    port: ConfiguredServerPort,
    hook: &codex_hook::CodexHookReport,
) -> Option<ClientEnvironment> {
    let processes = codex_client::codex_processes();
    let working_directory = hook.working_directory.as_ref().map(|directory| {
        let directory = directory.as_ref();
        std::fs::canonicalize(directory).unwrap_or_else(|_| directory.into())
    });
    let mut found = codex_client::match_client(
        &processes,
        hook.conversation.as_ref(),
        working_directory.as_deref(),
    );
    if matches!(found, ClientMatch::SharedDirectory(_))
        && !matches!(hook.event, Some(AgentEvent::SessionEnded(_)))
    {
        let agents = read_local_agents(port, Duration::from_secs(1)).await.ok()?;
        let live: Vec<_> = agents
            .as_slice()
            .iter()
            .filter(|agent| agent.thread.harness == AgentHarness::Codex)
            .map(|agent| (agent.pane, agent.thread.conversation.as_ref()))
            .collect();
        found = found.resolve(hook.conversation.as_ref(), &live);
    }
    match found {
        ClientMatch::Client(environment) => Some(environment.clone()),
        ClientMatch::Unattended | ClientMatch::Unknown | ClientMatch::SharedDirectory(_) => {
            matches!(hook.event, Some(AgentEvent::SessionEnded(_))).then(ClientEnvironment::current)
        }
    }
}

/// The context use the hook's transcript records and the title Codex's session index gives the
/// conversation; what cannot be read stays unknown.
fn codex_status(hook: &codex_hook::CodexHookReport) -> AgentStatusLine {
    let mut measured = hook
        .transcript_path
        .as_deref()
        .and_then(|path| file_tail(Path::new(path), CODEX_TRANSCRIPT_TAIL_BYTES_MAX))
        .map_or_default(|tail| codex_hook::transcript_context(&tail));
    let codex_home = std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .filter(|home| home.is_absolute())
        .or_else(|| std::env::home_dir().map(|home| home.join(CODEX_DEFAULT_HOME_NAME)));
    measured.session_name = codex_home
        .and_then(|home| {
            file_tail(
                &home.join(CODEX_SESSION_INDEX_FILE_NAME),
                CODEX_SESSION_INDEX_TAIL_BYTES_MAX,
            )
        })
        .and_then(|tail| codex_hook::session_index_title(&tail, &hook.conversation));
    measured
}

/// The last `bytes_max` bytes of the file at `path`, or `None` when it cannot be read.
fn file_tail(path: &Path, bytes_max: u64) -> Option<Vec<u8>> {
    let mut file = std::fs::File::open(path).ok()?;
    let length = file.metadata().ok()?.len();
    file.seek(std::io::SeekFrom::Start(length.saturating_sub(bytes_max)))
        .ok()?;
    let mut tail = Vec::new();
    file.take(bytes_max).read_to_end(&mut tail).ok()?;
    Some(tail)
}

async fn watch(port: ConfiguredServerPort) -> Result<Outcome, Error> {
    let client = rpc::connect(port).await?;
    rpc::with_stream_connection(&client, port, async |connection| {
        let stream = connection
            .open(pb::stream_open::Request::Agents(
                watch_environment::watch_request(|name| std::env::var(name).ok()),
            ))
            .await
            .map_err(|error| rpc::stream_error(&error))?;
        match stdio_frames::forward_until_input_closes(stream).await {
            ForwardEnd::ReaderLeft => Ok(Outcome::silent()),
            ForwardEnd::StreamEnded { failure, .. } => Err(Error::Unavailable(match failure {
                None => "the server ended the agent stream".to_owned(),
                Some(failure) => format!("the agent stream failed: {failure}"),
            })),
        }
    })
    .await
}

#[cfg(test)]
mod tests {
    use clap::Parser as _;

    use super::*;

    #[derive(Debug, clap::Parser)]
    struct Command {
        #[command(subcommand)]
        command: AgentsCommand,
    }

    fn parse(arguments: &[&str]) -> Result<AgentsCommand, clap::Error> {
        Command::try_parse_from(std::iter::once("agents").chain(arguments.iter().copied()))
            .map(|command| command.command)
    }

    #[test]
    fn thread_verbs_name_a_thread_by_harness_and_conversation() {
        assert!(matches!(
            parse(&["close", "codex", "c-1"]),
            Ok(AgentsCommand::Close(_))
        ));
        assert!(parse(&["reopen", "claude", "c-1"]).is_ok());
        assert!(parse(&["close", "c-1"]).is_err());
        assert!(parse(&["history", "--before", "1.claude.c-1", "--limit", "5"]).is_ok());
        assert!(parse(&["history", "--limit", "51"]).is_err());
    }

    #[test]
    fn a_report_reads_one_source() {
        assert!(matches!(
            parse(&["report", "--codex"]),
            Ok(AgentsCommand::Report {
                status_line: false,
                codex: true
            })
        ));
        assert!(parse(&["report", "--codex", "--status-line"]).is_err());
    }

    #[test]
    fn a_file_tail_keeps_the_end() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("transcript.jsonl");
        std::fs::write(&path, "first\nsecond\n").unwrap();
        assert_eq!(file_tail(&path, 7).as_deref(), Some(&b"second\n"[..]));
        assert_eq!(
            file_tail(&path, 1024).as_deref(),
            Some(&b"first\nsecond\n"[..])
        );
        assert_eq!(file_tail(&directory.path().join("missing"), 7), None);
    }

    #[test]
    fn answers_take_exactly_one_choice() {
        let base = ["answer", "--conversation", "c-1", "--revision", "4"];
        let answer = |extra: &[&str]| {
            let arguments: Vec<_> = base.iter().chain(extra).copied().collect();
            match parse(&arguments) {
                Ok(AgentsCommand::Answer(arguments)) => Ok(arguments.choice.answer()),
                Ok(_) => Err(clap::error::ErrorKind::InvalidSubcommand),
                Err(error) => Err(error.kind()),
            }
        };
        assert_eq!(answer(&["--allow"]), Ok(AgentAnswer::AllowOnce));
        assert_eq!(answer(&["--option", "2"]), Ok(AgentAnswer::Option(2)));
        assert_eq!(answer(&["--retry"]), Ok(AgentAnswer::Retry));
        assert!(answer(&[]).is_err());
        assert!(answer(&["--allow", "--deny"]).is_err());
    }

    #[test]
    fn a_refused_answer_names_its_reason_for_the_relaying_host() {
        use prost::Message as _;

        let dialog_open = tonic::Status::with_details(
            tonic::Code::FailedPrecondition,
            "the dialog is still open",
            pb::ErrorDetail {
                reason: pb::ErrorReason::AgentDialogOpen.into(),
                ..pb::ErrorDetail::default()
            }
            .encode_to_vec()
            .into(),
        );
        let refusal = answer_refusal(&dialog_open);
        assert_eq!(refusal.code, ExitCode::Conflict);
        assert_eq!(refusal.stdout, "ERROR_REASON_AGENT_DIALOG_OPEN\n");
        assert_eq!(refusal.stderr, "mimux: the dialog is still open\n");

        let reasonless = answer_refusal(&tonic::Status::failed_precondition("moved on"));
        assert_eq!(reasonless.code, ExitCode::Conflict);
        assert_eq!(reasonless.stdout, "");
    }
}
