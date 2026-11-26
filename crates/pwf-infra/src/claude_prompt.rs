//! Runs the `claude` CLI as an isolated one-shot model: no CLAUDE.md, settings, tools, MCP
//! servers, or session history load, and extended thinking stays off.

use std::{
    ffi::OsStr,
    io,
    process::{ExitStatus, Stdio},
};

use pwf_models::session::AgentModel;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

/// Disables extended thinking so the model answers directly.
const SETTINGS: &str = r#"{"alwaysThinkingEnabled":false}"#;

#[derive(Debug, thiserror::Error)]
pub(crate) enum ClaudePromptError {
    #[error("could not run claude: {0}")]
    Io(#[source] io::Error),
    #[error("claude answer exceeded {} KiB", .answer_bytes_max / 1024)]
    AnswerTooLarge { answer_bytes_max: usize },
    #[error("claude exited with {0}")]
    Failed(ExitStatus),
}

/// Sends `prompt` on standard input under `instructions` as the system prompt, and returns the
/// answer once the program exits successfully with at most `answer_bytes_max` bytes of output.
///
/// The caller bounds the wait; dropping the future kills the program.
pub(crate) async fn run_claude_prompt(
    program: &OsStr,
    model: &AgentModel,
    instructions: &str,
    prompt: &str,
    answer_bytes_max: usize,
) -> Result<String, ClaudePromptError> {
    let mut child = tokio::process::Command::new(program)
        .args(["-p", "--model", model.as_ref()])
        .args(["--effort", "low", "--settings", SETTINGS])
        .args([
            "--tools",
            "",
            "--strict-mcp-config",
            "--setting-sources",
            "",
        ])
        .args(["--no-session-persistence", "--disable-slash-commands"])
        .args(["--system-prompt", instructions, "--output-format", "text"])
        // Keeps the model clear of any project the server runs in.
        .current_dir(std::env::temp_dir())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(ClaudePromptError::Io)?;
    let stdin = child.stdin.take();
    let stdout = child.stdout.take();
    // Writing and reading together keeps a prompt larger than the pipe buffer from deadlocking
    // against a program that answers before it reads all of it.
    let write = async {
        let Some(mut stdin) = stdin else {
            return Ok(());
        };
        match stdin.write_all(prompt.as_bytes()).await {
            // A program that exits without reading its prompt reports itself through its status.
            Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(()),
            result => result,
        }
    };
    let read = async {
        let mut output = Vec::new();
        if let Some(stdout) = stdout {
            stdout
                .take(answer_bytes_max as u64 + 1)
                .read_to_end(&mut output)
                .await?;
        }
        Ok::<_, io::Error>(output)
    };
    let (written, output) = tokio::join!(write, read);
    written.map_err(ClaudePromptError::Io)?;
    let output = output.map_err(ClaudePromptError::Io)?;
    if output.len() > answer_bytes_max {
        return Err(ClaudePromptError::AnswerTooLarge { answer_bytes_max });
    }
    let status = child.wait().await.map_err(ClaudePromptError::Io)?;
    if !status.success() {
        return Err(ClaudePromptError::Failed(status));
    }
    Ok(String::from_utf8_lossy(&output).into_owned())
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use std::{ffi::OsString, time::Duration};

    use super::*;

    fn fake_claude(directory: &tempfile::TempDir, script: &str) -> OsString {
        use std::os::unix::fs::PermissionsExt as _;

        let program = directory.path().join("claude");
        std::fs::write(&program, script).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        program.into_os_string()
    }

    async fn run(program: &OsStr, prompt: &str) -> Result<String, ClaudePromptError> {
        tokio::time::timeout(
            Duration::from_secs(10),
            run_claude_prompt(
                program,
                &"test-model".parse().unwrap(),
                "instructions",
                prompt,
                256 * 1024,
            ),
        )
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn answers_beyond_the_pipe_buffer_arrive_while_a_large_prompt_is_written() {
        let directory = tempfile::tempdir().unwrap();
        let program = fake_claude(
            &directory,
            "#!/bin/sh\nhead -c 100000 /dev/zero | tr '\\0' a\ncat >/dev/null\n",
        );

        let answer = run(&program, &"p".repeat(200_000)).await.unwrap();

        assert_eq!(answer, "a".repeat(100_000));
    }

    #[tokio::test]
    async fn a_program_that_exits_without_reading_reports_its_status() {
        let directory = tempfile::tempdir().unwrap();
        let program = fake_claude(&directory, "#!/bin/sh\nexit 3\n");

        let error = run(&program, &"p".repeat(200_000)).await.unwrap_err();

        assert!(
            matches!(&error, ClaudePromptError::Failed(status) if status.code() == Some(3)),
            "{error:?}"
        );
    }
}
