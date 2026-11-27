//! Detects the questions a turn's final message asks its owner, through a fast Claude model that
//! the `claude` CLI runs as an isolated one-shot: no CLAUDE.md, settings, hooks, tools, MCP
//! servers, or session history load, and the instructions, which stay the same for every call,
//! form the prompt's cached prefix.

use std::{
    ffi::OsStr,
    io,
    path::{Path, PathBuf},
    process::{ExitStatus, Stdio},
    time::Duration,
};

use mimux_models::{
    agents::{
        AgentText, AgentTurnMessage, AgentTurnQuestion, AgentTurnQuestionOptions,
        AgentTurnQuestions,
    },
    ask::AskModel,
};
use serde::Deserialize;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

pub mod config;

const EXECUTABLE_NAME: &str = "claude";
const INSTRUCTIONS: &str = include_str!("agent_turn_questions.md");
/// The structure Claude Code makes the model answer with, which its `structured_output` holds.
const ANSWER_SCHEMA: &str = r#"{"type":"object","properties":{"questions":{"type":"array","maxItems":8,"items":{"type":"object","properties":{"kind":{"type":"string","enum":["confirmation","choice","open"]},"text":{"type":"string"},"options":{"type":"array","maxItems":9,"items":{"type":"string"}}},"required":["kind","text","options"],"additionalProperties":false}}},"required":["questions"],"additionalProperties":false}"#;
/// Thinking adds latency without helping extraction, and hooks would report a session nobody
/// started.
const SETTINGS: &str = r#"{"alwaysThinkingEnabled":false,"disableAllHooks":true}"#;
/// Covers Claude Code's cold start and a slow answer.
const DETECTION_DURATION_MAX: Duration = Duration::from_secs(90);
const ANSWER_BYTES_MAX: usize = 256 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum DetectAgentTurnQuestionsError {
    #[error("could not run claude: {0}")]
    Io(#[source] io::Error),
    #[error("claude did not answer within {} seconds", DETECTION_DURATION_MAX.as_secs())]
    TimedOut,
    #[error("claude's answer exceeded {} KiB", ANSWER_BYTES_MAX / 1024)]
    AnswerTooLarge,
    #[error("claude exited with {0}")]
    Failed(ExitStatus),
    #[error("claude reported an error: {0}")]
    Refused(String),
    #[error("claude's answer is not the questions structure: {0}")]
    Unreadable(String),
}

/// Runs `claude -p` with a fixed model to find a turn's questions.
#[derive(Clone, Debug)]
pub struct ClaudeTurnQuestionDetector {
    executable: PathBuf,
    model: AskModel,
}

impl ClaudeTurnQuestionDetector {
    /// A detector running the first `claude` on `path`, else the native installer's
    /// `~/.local/bin/claude`; `None` when neither is installed.
    #[must_use]
    pub fn find(
        model: AskModel,
        path: Option<&OsStr>,
        home_directory: Option<&Path>,
    ) -> Option<Self> {
        let installed = home_directory.map(|home| home.join(".local/bin").join(EXECUTABLE_NAME));
        Some(Self::new(
            crate::claude_usage::find_executable(EXECUTABLE_NAME, path, installed)?,
            model,
        ))
    }

    #[must_use]
    pub const fn new(executable: PathBuf, model: AskModel) -> Self {
        Self { executable, model }
    }

    /// The questions `message` asks its owner; `None` when it asks none.
    pub async fn detect(
        &self,
        message: &AgentTurnMessage,
    ) -> Result<Option<AgentTurnQuestions>, DetectAgentTurnQuestionsError> {
        let output = tokio::time::timeout(DETECTION_DURATION_MAX, self.run(message.as_ref()))
            .await
            .map_err(|_| DetectAgentTurnQuestionsError::TimedOut)??;
        parse_answer(&output)
    }

    async fn run(&self, prompt: &str) -> Result<Vec<u8>, DetectAgentTurnQuestionsError> {
        let mut child = tokio::process::Command::new(&self.executable)
            .args(["-p", "--model", self.model.as_str()])
            .args(["--effort", "low", "--settings", SETTINGS])
            .args([
                "--tools",
                "",
                "--strict-mcp-config",
                "--setting-sources",
                "",
            ])
            .args(["--no-session-persistence", "--disable-slash-commands"])
            .args(["--system-prompt", INSTRUCTIONS])
            .args(["--output-format", "json", "--json-schema", ANSWER_SCHEMA])
            // Keeps the model clear of any project the server runs in.
            .current_dir(std::env::temp_dir())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(DetectAgentTurnQuestionsError::Io)?;
        let stdin = child.stdin.take();
        let stdout = child.stdout.take();
        // Writing and reading together keeps a message larger than the pipe buffer from
        // deadlocking against a program that answers before it reads all of it.
        let write = async {
            let Some(mut stdin) = stdin else {
                return Ok(());
            };
            match stdin.write_all(prompt.as_bytes()).await {
                // A program that exits without reading reports itself through its status.
                Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(()),
                result => result,
            }
        };
        let read = async {
            let mut output = Vec::new();
            if let Some(stdout) = stdout {
                stdout
                    .take(ANSWER_BYTES_MAX as u64 + 1)
                    .read_to_end(&mut output)
                    .await?;
            }
            Ok::<_, io::Error>(output)
        };
        let (written, output) = tokio::join!(write, read);
        written.map_err(DetectAgentTurnQuestionsError::Io)?;
        let output = output.map_err(DetectAgentTurnQuestionsError::Io)?;
        if output.len() > ANSWER_BYTES_MAX {
            return Err(DetectAgentTurnQuestionsError::AnswerTooLarge);
        }
        let status = child
            .wait()
            .await
            .map_err(DetectAgentTurnQuestionsError::Io)?;
        if !status.success() {
            return Err(DetectAgentTurnQuestionsError::Failed(status));
        }
        Ok(output)
    }
}

/// What `claude -p --output-format json` prints.
#[derive(Deserialize)]
struct ClaudeResult {
    #[serde(default)]
    is_error: bool,
    result: Option<String>,
    structured_output: Option<DetectedQuestions>,
}

#[derive(Deserialize)]
struct DetectedQuestions {
    questions: Vec<DetectedQuestion>,
}

#[derive(Deserialize)]
struct DetectedQuestion {
    kind: String,
    text: String,
    #[serde(default)]
    options: Vec<String>,
}

fn parse_answer(
    output: &[u8],
) -> Result<Option<AgentTurnQuestions>, DetectAgentTurnQuestionsError> {
    let answer: ClaudeResult = serde_json::from_slice(output)
        .map_err(|error| DetectAgentTurnQuestionsError::Unreadable(error.to_string()))?;
    if answer.is_error {
        return Err(DetectAgentTurnQuestionsError::Refused(
            answer.result.unwrap_or_default(),
        ));
    }
    let detected = answer.structured_output.ok_or_else(|| {
        DetectAgentTurnQuestionsError::Unreadable("no structured output".to_owned())
    })?;
    Ok(AgentTurnQuestions::from_detected(
        detected.questions.iter().filter_map(question).collect(),
    ))
}

/// Skips a question without text, and reads a choice without usable options as open.
fn question(detected: &DetectedQuestion) -> Option<AgentTurnQuestion> {
    let text = AgentText::from_text(&detected.text)?;
    Some(match detected.kind.as_str() {
        "confirmation" => AgentTurnQuestion::Confirmation(text),
        "choice" => {
            let options = detected
                .options
                .iter()
                .filter_map(|option| AgentText::from_text(option))
                .collect();
            match AgentTurnQuestionOptions::try_new(options) {
                Ok(options) => AgentTurnQuestion::Choice { text, options },
                Err(_) => AgentTurnQuestion::Open(text),
            }
        }
        _ => AgentTurnQuestion::Open(text),
    })
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;

    fn fake_claude(directory: &tempfile::TempDir, script: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt as _;

        let program = directory.path().join("claude");
        std::fs::write(&program, script).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        program
    }

    fn detector(program: PathBuf) -> ClaudeTurnQuestionDetector {
        ClaudeTurnQuestionDetector::new(
            program,
            AskModel::try_new("claude-haiku-5-5".to_owned()).unwrap(),
        )
    }

    fn message(text: &str) -> AgentTurnMessage {
        AgentTurnMessage::from_text(text).unwrap()
    }

    #[tokio::test]
    async fn the_message_goes_on_stdin_under_the_model_and_the_answer_becomes_questions() {
        let directory = tempfile::tempdir().unwrap();
        let received = directory.path().join("received");
        let program = fake_claude(
            &directory,
            &format!(
                r#"#!/bin/sh
printf '%s\n' "$@" > '{arguments}'
cat > '{stdin}'
printf '%s' '{{"type":"result","is_error":false,"structured_output":{{"questions":[{{"kind":"open","text":"Prune old versions?","options":[]}},{{"kind":"choice","text":"Which store?","options":["SQLite","Files"]}},{{"kind":"choice","text":"Lone option?","options":["Only"]}},{{"kind":"confirmation","text":"Should I start on step 1?","options":[]}},{{"kind":"open","text":"  ","options":[]}}]}}}}'
"#,
                arguments = received.with_extension("arguments").display(),
                stdin = received.with_extension("stdin").display(),
            ),
        );

        let questions = detector(program)
            .detect(&message("Done.\n\nShould I start on step 1?"))
            .await
            .unwrap()
            .unwrap();

        let text = |value: &str| AgentText::from_text(value).unwrap();
        assert_eq!(
            questions.as_slice(),
            [
                AgentTurnQuestion::Open(text("Prune old versions?")),
                AgentTurnQuestion::Choice {
                    text: text("Which store?"),
                    options: AgentTurnQuestionOptions::try_new(vec![text("SQLite"), text("Files")])
                        .unwrap(),
                },
                AgentTurnQuestion::Open(text("Lone option?")),
                AgentTurnQuestion::Confirmation(text("Should I start on step 1?")),
            ]
        );
        assert_eq!(
            std::fs::read_to_string(received.with_extension("stdin")).unwrap(),
            "Done.\n\nShould I start on step 1?"
        );
        let arguments = std::fs::read_to_string(received.with_extension("arguments")).unwrap();
        let arguments: Vec<_> = arguments.lines().collect();
        assert!(
            arguments
                .windows(2)
                .any(|pair| pair == ["--model", "claude-haiku-5-5"])
        );
        assert!(arguments.windows(2).any(|pair| pair == ["--tools", ""]));
        assert!(arguments.contains(&"--json-schema"));
    }

    #[tokio::test]
    async fn an_answer_without_questions_is_none() {
        let directory = tempfile::tempdir().unwrap();
        let program = fake_claude(
            &directory,
            "#!/bin/sh\ncat > /dev/null\nprintf '%s' '{\"is_error\":false,\"structured_output\":{\"questions\":[]}}'\n",
        );
        assert_eq!(
            detector(program)
                .detect(&message("All tests pass."))
                .await
                .unwrap(),
            None
        );
    }

    #[tokio::test]
    async fn a_failed_run_or_a_reported_error_is_an_error() {
        let directory = tempfile::tempdir().unwrap();
        let failing = fake_claude(&directory, "#!/bin/sh\ncat > /dev/null\nexit 3\n");
        assert!(matches!(
            detector(failing).detect(&message("Done?")).await,
            Err(DetectAgentTurnQuestionsError::Failed(_))
        ));
        let refusing = directory.path().join("refusing");
        std::fs::rename(
            fake_claude(
                &directory,
                "#!/bin/sh\ncat > /dev/null\nprintf '%s' '{\"is_error\":true,\"result\":\"Not logged in\"}'\n",
            ),
            &refusing,
        )
        .unwrap();
        assert!(matches!(
            detector(refusing).detect(&message("Done?")).await,
            Err(DetectAgentTurnQuestionsError::Refused(reason)) if reason == "Not logged in"
        ));
    }
}
