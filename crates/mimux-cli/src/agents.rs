//! Reports Claude Code agents from their hooks, streams this machine's agents to the hosts that
//! observe it, and answers agents for them.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use clap::{Args, Subcommand};
use futures_util::StreamExt as _;
use mimux_client::request;
use mimux_models::{
    agents::{AgentActivityRevision, AgentAnswer, AgentConversationId, AgentReport, AgentTime},
    connections::ConfiguredServerPort,
};
use mimux_wire::{
    agents::{
        AgentAnswerRequest, AgentReportRequest,
        claude_hook::{self, ClaudeHookReport},
        session_environment,
    },
    pb,
};
use tokio::io::AsyncWriteExt as _;

use crate::{
    error::Error,
    output::{ExitCode, Outcome},
    rpc,
};

/// Bounds a report, so a stalled server cannot hold a hook.
const REPORT_DURATION_MAX: Duration = Duration::from_secs(3);

#[derive(Debug, Args)]
pub(crate) struct Arguments {
    #[command(subcommand)]
    command: AgentsCommand,
}

#[derive(Debug, Subcommand)]
enum AgentsCommand {
    /// Report a Claude Code hook's or status line's input to the local server. Exits
    /// successfully without reporting outside tmux or while the server is down.
    Report {
        /// Read the status line's input instead of a hook's.
        #[arg(long)]
        status_line: bool,
    },
    /// Stream this machine's agents as length-prefixed protobuf snapshots until input closes,
    /// for the servers that observe this host over SSH.
    Watch,
    /// Answer a waiting or failed agent on this machine.
    Answer(AnswerArguments),
}

#[derive(Debug, Args)]
struct AnswerArguments {
    #[arg(long, value_parser = parse_conversation)]
    conversation: AgentConversationId,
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
    /// Ask a failed turn to continue.
    #[arg(long)]
    retry: bool,
}

impl AnswerChoice {
    fn answer(&self) -> AgentAnswer {
        match (self.allow, self.deny, self.option) {
            (true, _, _) => AgentAnswer::AllowOnce,
            (_, true, _) => AgentAnswer::Deny,
            (_, _, Some(index)) => AgentAnswer::Option(index),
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
        AgentsCommand::Report { status_line } => {
            let observed_at = now();
            if let Err(error) = report(port, status_line, observed_at).await {
                // Hooks must not fail the agent, so the reason only reaches the hook's log.
                return Ok(Outcome {
                    code: ExitCode::Success,
                    stdout: String::new(),
                    stderr: format!("mimux agents report: {error}\n"),
                });
            }
            Ok(silent())
        }
        AgentsCommand::Watch => watch(port).await,
        AgentsCommand::Answer(arguments) => {
            let client = rpc::connect(port).await?;
            let answer = AgentAnswerRequest {
                host: None,
                conversation: arguments.conversation.clone(),
                revision: AgentActivityRevision::new(arguments.revision),
                answer: arguments.choice.answer(),
            };
            client
                .agents()
                .answer_agent(request(pb::AnswerAgentRequest::from(&answer)))
                .await
                .map_err(|status| rpc::error(&status))?;
            Ok(silent())
        }
    }
}

/// Succeeds without output, which a hook, a status line, or an observing host would misread.
const fn silent() -> Outcome {
    Outcome {
        code: ExitCode::Success,
        stdout: String::new(),
        stderr: String::new(),
    }
}

fn now() -> AgentTime {
    let micros = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_micros()).unwrap_or(i64::MAX)
        });
    AgentTime::from_unix_micros(micros)
}

async fn report(
    port: ConfiguredServerPort,
    status_line: bool,
    observed_at: AgentTime,
) -> Result<(), Error> {
    let tmux = std::env::var("TMUX").unwrap_or_default();
    let pane = std::env::var("TMUX_PANE").unwrap_or_default();
    let (Some(socket), Some(pane)) = (
        session_environment::tmux_socket_path(&tmux),
        session_environment::tmux_pane(&pane),
    ) else {
        return Ok(());
    };
    let input = std::io::stdin().lock();
    let decoded = if status_line {
        claude_hook::decode_status_line(input)
    } else {
        claude_hook::decode_hook(input)
    };
    let Some(ClaudeHookReport {
        conversation,
        event,
    }) = decoded.map_err(|error| Error::InvalidInvocation(error.to_string()))?
    else {
        return Ok(());
    };
    let tasks = std::env::var("PWF_SESSION")
        .map(|session| session_environment::pwf_session_tasks(&session))
        .unwrap_or_default();
    let report = AgentReportRequest {
        tmux_socket_path: socket.to_owned(),
        report: AgentReport {
            conversation,
            pane,
            observed_at,
            tasks,
            event,
        },
    };
    tokio::time::timeout(REPORT_DURATION_MAX, async {
        rpc::connect(port)
            .await?
            .agents()
            .report_agent_event(request(pb::ReportAgentEventRequest::from(&report)))
            .await
            .map_err(|status| rpc::error(&status))
    })
    .await
    .map_err(|_| Error::Unavailable("the server did not take the report in time".to_owned()))??;
    Ok(())
}

/// Resolves once standard input reaches its end. Tokio's standard input reads block runtime
/// shutdown until they return, so a detached thread reads it instead; the process exits without
/// waiting for that thread.
fn input_closure() -> tokio::sync::oneshot::Receiver<()> {
    let (closed, closure) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let mut discarded = [0; 256];
        let mut input = std::io::stdin().lock();
        while matches!(std::io::Read::read(&mut input, &mut discarded), Ok(read) if read > 0) {}
        let _ = closed.send(());
    });
    closure
}

async fn watch(port: ConfiguredServerPort) -> Result<Outcome, Error> {
    let client = rpc::connect(port).await?;
    let bootstrap = client
        .connections()
        .open_stream_connection(request(pb::OpenStreamConnectionRequest {}))
        .await
        .map_err(|status| rpc::error(&status))?
        .into_inner();
    let origin = format!("http://127.0.0.1:{port}");
    let unavailable =
        |error: mimux_client::streaming::StreamError| Error::Unavailable(error.to_string());
    let connection = mimux_client::streaming::StreamConnection::connect(bootstrap, &origin)
        .await
        .map_err(unavailable)?;
    let mut stream = connection
        .open(pb::stream_open::Request::Agents(pb::WatchAgentsRequest {
            local_only: true,
        }))
        .await
        .map_err(unavailable)?;
    let mut input_closed = input_closure();
    let mut output = tokio::io::stdout();
    let result = loop {
        tokio::select! {
            _ = &mut input_closed => break Ok(()),
            frame = stream.next() => {
                let Some(Ok(frame)) = frame else {
                    break Err(Error::Unavailable("the server ended the agent stream".to_owned()));
                };
                let length = u32::try_from(frame.len())
                    .map_err(|_| Error::Unexpected("an agent snapshot is too large".to_owned()))?;
                let written = async {
                    output.write_all(&length.to_be_bytes()).await?;
                    output.write_all(&frame).await?;
                    output.flush().await
                };
                if written.await.is_err() { break Ok(()); }
            }
        }
    };
    connection.close().await;
    result.map(|()| silent())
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
}
