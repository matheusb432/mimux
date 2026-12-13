//! Another host's agents, observed and answered through its own Mimux.

use std::process::Stdio;

use anyhow::Context as _;
use mimux_application::ports::{RemoteAgentAnswerError, RemoteAgentClient};
use mimux_models::{
    RemoteHost,
    agents::{AgentActivityRevision, AgentAnswer, AgentHarness, AgentSyncCursor, AgentThreadKey},
};
use mimux_wire::pb::ErrorReason;
use tokio::{
    io::BufReader,
    process::{Child, ChildStderr, ChildStdout},
};

use super::{
    CONNECT_TIMEOUT_SECONDS_ATTACH, MIMUX_CONFLICT_EXIT_CODE, MIMUX_ERROR_PREFIX,
    MIMUX_NOT_FOUND_EXIT_CODE, SERVER_ALIVE_OPTIONS, SSH_FAILURE_EXIT_CODE, Ssh, SshRemoteHosts,
    UNSHARED_CONNECTION_OPTIONS,
    frames::{EndedStream, ended_stream, read_frame},
    remote_command, shown_stderr,
};

/// Asks the host's `mimux agents watch` for changes after its first snapshot; a Mimux that
/// predates them ignores the variable and keeps sending snapshots, which observers also follow.
const AGENTS_WATCH_CHANGES_VARIABLE_ASSIGNMENT: &str = "MIMUX_AGENTS_WATCH_CHANGES=1";
/// Asks for the host's rows after a cursor, as `<incarnation>:<sync_rev>` or `start`; a Mimux
/// that predates replication ignores it and sends no announcement. Matches the variable the
/// host's `mimux agents watch` reads.
const AGENTS_WATCH_SYNC_VARIABLE: &str = "MIMUX_AGENTS_WATCH_SYNC";
const AGENTS_WATCH_ROWS_ONLY_VARIABLE_ASSIGNMENT: &str = "MIMUX_AGENTS_WATCH_ROWS_ONLY=1";

/// What an observer that replicates a host's threads asks its watcher for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AgentWatchSync {
    /// Where the last pull of the host's rows stopped, or `None` to pull from the start.
    pub cursor: Option<AgentSyncCursor>,
    /// Rows without the host's live agents.
    pub rows_only: bool,
}

impl AgentWatchSync {
    fn assignments(self) -> Vec<String> {
        let cursor = self.cursor.map_or_else(
            || "start".to_owned(),
            |cursor| format!("{}:{}", cursor.incarnation.get(), cursor.sync_rev.get()),
        );
        let mut assignments = vec![format!("{AGENTS_WATCH_SYNC_VARIABLE}={cursor}")];
        if self.rows_only {
            assignments.push(AGENTS_WATCH_ROWS_ONLY_VARIABLE_ASSIGNMENT.to_owned());
        }
        assignments
    }
}
/// Bounds one snapshot frame, matching the stream frame bound of the host's Mimux.
const AGENT_FRAME_BYTES_MAX: usize = 1024 * 1024;

/// Streams another host's agents, one length-prefixed `WatchAgentsResponse` per frame: a snapshot,
/// then snapshots or changes to them.
pub struct SshAgentsObserver {
    host: RemoteHost,
    child: Child,
    output: BufReader<ChildStdout>,
    errors: Option<ChildStderr>,
}

impl SshAgentsObserver {
    /// The next snapshot frame. Fails with `ssh`'s explanation once the host's Mimux stops.
    pub async fn next_frame(&mut self) -> anyhow::Result<Vec<u8>> {
        match read_frame(&mut self.output, AGENT_FRAME_BYTES_MAX, "agent").await {
            Ok(Some(frame)) => Ok(frame),
            Ok(None) => Err(self.exit_reason().await),
            Err(error) => {
                let _ = self.child.start_kill();
                Err(error.context(format!("reading agents from {}", self.host)))
            }
        }
    }

    async fn exit_reason(&mut self) -> anyhow::Error {
        let host = &self.host;
        let EndedStream { status, stderr } =
            ended_stream(&mut self.child, self.errors.take()).await;
        match status {
            Some(Ok(status)) if status.code() == Some(SSH_FAILURE_EXIT_CODE) => {
                anyhow::anyhow!("cannot reach {host}: {stderr}")
            }
            Some(Ok(status)) => {
                anyhow::anyhow!("the Mimux on {host} stopped reporting agents ({status}): {stderr}")
            }
            Some(Err(error)) => {
                anyhow::Error::new(error).context(format!("waiting for ssh to {host}"))
            }
            None => anyhow::anyhow!("{host} closed its agent stream: {stderr}"),
        }
    }
}

/// The reason a host's `mimux agents answer` names on its output for a refusal; a host on an
/// earlier version names none.
fn answer_refusal_reason(stdout: &[u8]) -> Option<ErrorReason> {
    ErrorReason::from_str_name(std::str::from_utf8(stdout).ok()?.trim())
}

/// A host on an earlier version rejects `--questions` as an unknown argument without typing.
fn answer_arguments(answer: &AgentAnswer) -> Vec<String> {
    match answer {
        AgentAnswer::AllowOnce => vec!["--allow".to_owned()],
        AgentAnswer::Deny => vec!["--deny".to_owned()],
        AgentAnswer::Option(index) => vec!["--option".to_owned(), index.to_string()],
        AgentAnswer::Questions(answers) => {
            vec!["--questions".to_owned(), answers.to_string()]
        }
        AgentAnswer::Retry => vec!["--retry".to_owned()],
    }
}

impl Ssh {
    /// Runs `mimux agents watch` on the host on its own connection, without prompting for
    /// credentials, asking for its rows too when `sync` says how. The remote command ends when
    /// its input closes, so dropping the observer ends it on the host.
    fn watch_agents(
        &self,
        host: &RemoteHost,
        sync: Option<AgentWatchSync>,
    ) -> anyhow::Result<SshAgentsObserver> {
        let sync_assignments = sync.map_or_default(AgentWatchSync::assignments);
        let mut remote = vec!["env", AGENTS_WATCH_CHANGES_VARIABLE_ASSIGNMENT];
        remote.extend(sync_assignments.iter().map(String::as_str));
        remote.extend(["mimux", "agents", "watch"]);
        let mut command = tokio::process::Command::new(self.executable);
        command
            .arg("-T")
            .args(UNSHARED_CONNECTION_OPTIONS)
            .args(["-o", "BatchMode=yes", "-o"])
            .arg(format!("ConnectTimeout={CONNECT_TIMEOUT_SECONDS_ATTACH}"))
            .args(SERVER_ALIVE_OPTIONS)
            .arg("--")
            .arg(host.as_ref())
            .arg(remote_command(&remote))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut child = command
            .spawn()
            .with_context(|| format!("running {} for {host}", self.executable))?;
        let output = child.stdout.take().context("ssh has no output pipe")?;
        let errors = child.stderr.take();
        Ok(SshAgentsObserver {
            host: host.clone(),
            child,
            output: BufReader::new(output),
            errors,
        })
    }
}

impl SshRemoteHosts {
    /// Observes `host`'s agents through its own Mimux, and its rows when `sync` asks for them.
    pub fn watch_agents(
        &self,
        host: &RemoteHost,
        sync: Option<AgentWatchSync>,
    ) -> anyhow::Result<SshAgentsObserver> {
        self.ssh.watch_agents(host, sync)
    }
}

/// Answers through the host's own Mimux, which checks the revision there.
impl RemoteAgentClient for SshRemoteHosts {
    async fn answer_agent(
        &self,
        host: &RemoteHost,
        thread: &AgentThreadKey,
        revision: AgentActivityRevision,
        answer: &AgentAnswer,
    ) -> Result<(), RemoteAgentAnswerError> {
        let revision = revision.get().to_string();
        let mut arguments = vec![
            "agents",
            "answer",
            "--conversation",
            thread.conversation.as_ref(),
            "--revision",
            &revision,
        ];
        // Earlier versions take no harness and answer only Claude Code.
        if thread.harness == AgentHarness::Codex {
            arguments.push("--codex");
        }
        let answer = answer_arguments(answer);
        arguments.extend(answer.iter().map(String::as_str));
        let output = self
            .ssh
            .run_mimux(host, &arguments)
            .await
            .map_err(RemoteAgentAnswerError::Failed)?;
        if output.status.success() {
            return Ok(());
        }
        let stderr = shown_stderr(&output.stderr);
        Err(match output.status.code() {
            Some(MIMUX_NOT_FOUND_EXIT_CODE) => RemoteAgentAnswerError::NotFound(stderr),
            Some(MIMUX_CONFLICT_EXIT_CODE)
                if answer_refusal_reason(&output.stdout) == Some(ErrorReason::AgentDialogOpen) =>
            {
                RemoteAgentAnswerError::DialogOpen(
                    stderr.trim_prefix(MIMUX_ERROR_PREFIX).to_owned(),
                )
            }
            Some(MIMUX_CONFLICT_EXIT_CODE)
                if answer_refusal_reason(&output.stdout)
                    == Some(ErrorReason::AgentDialogNotShown) =>
            {
                RemoteAgentAnswerError::DialogNotShown(
                    stderr.trim_prefix(MIMUX_ERROR_PREFIX).to_owned(),
                )
            }
            Some(MIMUX_CONFLICT_EXIT_CODE) => RemoteAgentAnswerError::Conflict(stderr),
            Some(SSH_FAILURE_EXIT_CODE) => {
                RemoteAgentAnswerError::Unreachable(format!("cannot reach {host}: {stderr}"))
            }
            _ => RemoteAgentAnswerError::Failed(anyhow::anyhow!(
                "answering the agent on {host} failed: {stderr}"
            )),
        })
    }
}

#[cfg(all(test, unix))]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use mimux_models::agents::{AgentConversationId, AgentQuestionAnswers};

    use super::*;
    use crate::multiplexer::tests::fixture_executable;

    fn host() -> RemoteHost {
        RemoteHost::try_new("notebook".to_owned()).unwrap()
    }

    fn remote_hosts(body: &str) -> (tempfile::TempDir, SshRemoteHosts) {
        let (directory, executable) = fixture_executable(
            "ssh",
            &format!("printf '%s\\n' \"$@\" > \"$(dirname \"$0\")/arguments\"\n{body}"),
        );
        let hosts = SshRemoteHosts {
            ssh: Ssh::at(executable),
        };
        (directory, hosts)
    }

    fn arguments(directory: &tempfile::TempDir) -> Vec<String> {
        std::fs::read_to_string(directory.path().join("arguments"))
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    #[tokio::test]
    async fn observers_read_frames_then_explain_why_the_host_stopped() {
        let (directory, hosts) = remote_hosts(
            "printf '\\000\\000\\000\\001\\012'\necho 'Connection refused' >&2\nexit 255",
        );
        let mut observer = hosts.watch_agents(&host(), None).unwrap();
        assert_eq!(observer.next_frame().await.unwrap(), [10]);
        let error = observer.next_frame().await.unwrap_err().to_string();
        assert_eq!(error, "cannot reach notebook: Connection refused");
        let arguments = arguments(&directory);
        assert_eq!(
            arguments[arguments.len() - 2..],
            [
                "notebook",
                "'env' 'MIMUX_AGENTS_WATCH_CHANGES=1' 'mimux' 'agents' 'watch'"
            ]
        );
        assert!(arguments.contains(&"ControlPath=none".to_owned()));
    }

    #[tokio::test]
    async fn a_replicating_observer_names_its_cursor_and_whether_it_wants_agents() {
        let (directory, hosts) = remote_hosts("exit 255");
        let cursor = AgentSyncCursor {
            incarnation: mimux_models::agents::AgentStoreIncarnation::new(u64::MAX),
            sync_rev: mimux_models::agents::AgentSyncRevision::new(12),
        };
        for (sync, command) in [
            (
                AgentWatchSync {
                    cursor: Some(cursor),
                    rows_only: true,
                },
                "'env' 'MIMUX_AGENTS_WATCH_CHANGES=1' \
                 'MIMUX_AGENTS_WATCH_SYNC=18446744073709551615:12' \
                 'MIMUX_AGENTS_WATCH_ROWS_ONLY=1' 'mimux' 'agents' 'watch'",
            ),
            (
                AgentWatchSync {
                    cursor: None,
                    rows_only: false,
                },
                "'env' 'MIMUX_AGENTS_WATCH_CHANGES=1' 'MIMUX_AGENTS_WATCH_SYNC=start' \
                 'mimux' 'agents' 'watch'",
            ),
        ] {
            let mut observer = hosts.watch_agents(&host(), Some(sync)).unwrap();
            assert!(observer.next_frame().await.is_err());
            assert_eq!(
                arguments(&directory).last().map(String::as_str),
                Some(command)
            );
        }
    }

    #[tokio::test]
    async fn answers_run_the_hosts_mimux_and_map_its_refusals() {
        let conversation = AgentThreadKey {
            harness: AgentHarness::ClaudeCode,
            conversation: AgentConversationId::try_new("conv".to_owned()).unwrap(),
        };
        let revision = AgentActivityRevision::new(3);
        let (directory, hosts) = remote_hosts("exit 0");
        hosts
            .answer_agent(&host(), &conversation, revision, &AgentAnswer::Option(1))
            .await
            .unwrap();
        assert_eq!(
            arguments(&directory).last().map(String::as_str),
            Some(
                "'mimux' 'agents' 'answer' '--conversation' 'conv' '--revision' '3' '--option' '1'"
            )
        );
        let codex = AgentThreadKey {
            harness: AgentHarness::Codex,
            ..conversation.clone()
        };
        hosts
            .answer_agent(&host(), &codex, revision, &AgentAnswer::Retry)
            .await
            .unwrap();
        assert_eq!(
            arguments(&directory).last().map(String::as_str),
            Some(
                "'mimux' 'agents' 'answer' '--conversation' 'conv' '--revision' '3' '--codex' '--retry'"
            )
        );
        let whole_call: AgentQuestionAnswers = "1;0,2:Peas%2C%20Ana%27s".parse().unwrap();
        hosts
            .answer_agent(
                &host(),
                &conversation,
                revision,
                &AgentAnswer::Questions(whole_call),
            )
            .await
            .unwrap();
        assert!(
            arguments(&directory)
                .last()
                .unwrap()
                .ends_with(r"'--questions' '1;0,2:Peas%2C%20Ana'\''s'"),
            "{:?}",
            arguments(&directory)
        );
        for (status, expected) in [(4, "conflict"), (6, "not found"), (255, "unreachable")] {
            let (_directory, hosts) = remote_hosts(&format!("echo refused >&2\nexit {status}"));
            let error = hosts
                .answer_agent(&host(), &conversation, revision, &AgentAnswer::Deny)
                .await
                .unwrap_err();
            let kind = match error {
                RemoteAgentAnswerError::Conflict(_) => "conflict",
                RemoteAgentAnswerError::DialogOpen(_) => "dialog open",
                RemoteAgentAnswerError::DialogNotShown(_) => "dialog not shown",
                RemoteAgentAnswerError::NotFound(_) => "not found",
                RemoteAgentAnswerError::Unreachable(_) => "unreachable",
                RemoteAgentAnswerError::Failed(_) => "failed",
            };
            assert_eq!(kind, expected);
        }
        let (_directory, hosts) = remote_hosts(
            "echo ERROR_REASON_AGENT_DIALOG_OPEN\necho 'mimux: still open' >&2\nexit 4",
        );
        let error = hosts
            .answer_agent(&host(), &conversation, revision, &AgentAnswer::Option(0))
            .await
            .unwrap_err();
        assert!(
            matches!(&error, RemoteAgentAnswerError::DialogOpen(reason) if reason == "still open"),
            "{error:?}"
        );
        let (_directory, hosts) = remote_hosts(
            "echo ERROR_REASON_AGENT_DIALOG_NOT_SHOWN\necho 'mimux: another dialog' >&2\nexit 4",
        );
        let error = hosts
            .answer_agent(&host(), &conversation, revision, &AgentAnswer::AllowOnce)
            .await
            .unwrap_err();
        assert!(
            matches!(&error, RemoteAgentAnswerError::DialogNotShown(reason) if reason == "another dialog"),
            "{error:?}"
        );
    }
}
