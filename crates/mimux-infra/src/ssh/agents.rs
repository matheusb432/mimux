//! Another host's agents, observed and answered through its own Mimux.

use std::{process::Stdio, time::Duration};

use anyhow::Context as _;
use mimux_application::ports::{RemoteAgentAnswerError, RemoteAgentClient};
use mimux_models::{
    RemoteHost,
    agents::{AgentActivityRevision, AgentAnswer, AgentConversationId},
};
use tokio::{
    io::{AsyncRead, AsyncReadExt as _, BufReader},
    process::{Child, ChildStderr, ChildStdout},
};

use super::{
    CONNECT_TIMEOUT_SECONDS_ATTACH, MIMUX_CONFLICT_EXIT_CODE, MIMUX_NOT_FOUND_EXIT_CODE,
    SERVER_ALIVE_OPTIONS, SSH_FAILURE_EXIT_CODE, Ssh, SshRemoteHosts, UNSHARED_CONNECTION_OPTIONS,
    remote_command, shown_stderr,
};

/// Bounds one snapshot frame, matching the stream frame bound of the host's Mimux.
const AGENT_FRAME_BYTES_MAX: usize = 1024 * 1024;
const STDERR_BYTES_READ_MAX: u64 = 4096;
/// Bounds how long an ended observer waits for `ssh` to exit and explain why.
const EXIT_WAIT_MAX: Duration = Duration::from_secs(2);

/// Streams another host's agent snapshots, one length-prefixed `WatchAgentsResponse` per frame.
pub struct SshAgentsObserver {
    host: RemoteHost,
    child: Child,
    output: BufReader<ChildStdout>,
    errors: Option<ChildStderr>,
}

impl SshAgentsObserver {
    /// The next snapshot frame. Fails with `ssh`'s explanation once the host's Mimux stops.
    pub async fn next_frame(&mut self) -> anyhow::Result<Vec<u8>> {
        match read_frame(&mut self.output).await {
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
        let status = tokio::time::timeout(EXIT_WAIT_MAX, self.child.wait()).await;
        let mut stderr = Vec::new();
        if let Some(errors) = self.errors.take() {
            let _ = tokio::time::timeout(
                EXIT_WAIT_MAX,
                errors.take(STDERR_BYTES_READ_MAX).read_to_end(&mut stderr),
            )
            .await;
        }
        let stderr = shown_stderr(&stderr);
        match status {
            Ok(Ok(status)) if status.code() == Some(SSH_FAILURE_EXIT_CODE) => {
                anyhow::anyhow!("cannot reach {host}: {stderr}")
            }
            Ok(Ok(status)) => {
                anyhow::anyhow!("the Mimux on {host} stopped reporting agents ({status}): {stderr}")
            }
            Ok(Err(error)) => {
                anyhow::Error::new(error).context(format!("waiting for ssh to {host}"))
            }
            Err(_) => {
                let _ = self.child.start_kill();
                anyhow::anyhow!("{host} closed its agent stream: {stderr}")
            }
        }
    }
}

/// Reads one frame, or `None` at the end of the output between frames.
async fn read_frame(output: &mut (impl AsyncRead + Unpin)) -> anyhow::Result<Option<Vec<u8>>> {
    let mut length = [0; 4];
    match output.read_exact(&mut length).await {
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(error) => return Err(error.into()),
    }
    let length = usize::try_from(u32::from_be_bytes(length))?;
    anyhow::ensure!(
        length <= AGENT_FRAME_BYTES_MAX,
        "an agent frame of {length} bytes exceeds {AGENT_FRAME_BYTES_MAX}"
    );
    let mut frame = vec![0; length];
    output
        .read_exact(&mut frame)
        .await
        .context("the agent stream ended within a frame")?;
    Ok(Some(frame))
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
    /// credentials. The remote command ends when its input closes, so dropping the observer ends
    /// it on the host.
    fn watch_agents(&self, host: &RemoteHost) -> anyhow::Result<SshAgentsObserver> {
        let mut command = tokio::process::Command::new(self.executable);
        command
            .arg("-T")
            .args(UNSHARED_CONNECTION_OPTIONS)
            .args(["-o", "BatchMode=yes", "-o"])
            .arg(format!("ConnectTimeout={CONNECT_TIMEOUT_SECONDS_ATTACH}"))
            .args(SERVER_ALIVE_OPTIONS)
            .arg("--")
            .arg(host.as_ref())
            .arg(remote_command(&["mimux", "agents", "watch"]))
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
    /// Observes `host`'s agents through its own Mimux.
    pub fn watch_agents(&self, host: &RemoteHost) -> anyhow::Result<SshAgentsObserver> {
        self.ssh.watch_agents(host)
    }
}

/// Answers through the host's own Mimux, which checks the revision there.
impl RemoteAgentClient for SshRemoteHosts {
    async fn answer_agent(
        &self,
        host: &RemoteHost,
        conversation: &AgentConversationId,
        revision: AgentActivityRevision,
        answer: &AgentAnswer,
    ) -> Result<(), RemoteAgentAnswerError> {
        let revision = revision.get().to_string();
        let mut arguments = vec![
            "agents",
            "answer",
            "--conversation",
            conversation.as_ref(),
            "--revision",
            &revision,
        ];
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
    use mimux_models::agents::AgentQuestionAnswers;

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
        let mut hosts = SshRemoteHosts::new(directory.path().to_owned());
        hosts.ssh = Ssh::at(executable);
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
    async fn frames_are_length_prefixed_and_bounded() {
        let mut input: &[u8] = &[0, 0, 0, 2, 7, 8, 0, 0, 0, 0];
        assert_eq!(read_frame(&mut input).await.unwrap(), Some(vec![7, 8]));
        assert_eq!(read_frame(&mut input).await.unwrap(), Some(vec![]));
        assert_eq!(read_frame(&mut input).await.unwrap(), None);
        let mut truncated: &[u8] = &[0, 0, 0, 3, 1];
        assert!(read_frame(&mut truncated).await.is_err());
        let mut oversized: &[u8] = &u32::MAX.to_be_bytes();
        assert!(read_frame(&mut oversized).await.is_err());
    }

    #[tokio::test]
    async fn observers_read_frames_then_explain_why_the_host_stopped() {
        let (directory, hosts) = remote_hosts(
            "printf '\\000\\000\\000\\001\\012'\necho 'Connection refused' >&2\nexit 255",
        );
        let mut observer = hosts.watch_agents(&host()).unwrap();
        assert_eq!(observer.next_frame().await.unwrap(), [10]);
        let error = observer.next_frame().await.unwrap_err().to_string();
        assert_eq!(error, "cannot reach notebook: Connection refused");
        let arguments = arguments(&directory);
        assert_eq!(
            arguments[arguments.len() - 2..],
            ["notebook", "'mimux' 'agents' 'watch'"]
        );
        assert!(arguments.contains(&"ControlPath=none".to_owned()));
    }

    #[tokio::test]
    async fn answers_run_the_hosts_mimux_and_map_its_refusals() {
        let conversation = AgentConversationId::try_new("conv".to_owned()).unwrap();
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
                RemoteAgentAnswerError::NotFound(_) => "not found",
                RemoteAgentAnswerError::Unreachable(_) => "unreachable",
                RemoteAgentAnswerError::Failed(_) => "failed",
            };
            assert_eq!(kind, expected);
        }
    }
}
