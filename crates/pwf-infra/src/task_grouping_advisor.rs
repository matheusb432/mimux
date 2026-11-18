//! Asks a Claude model, through the `claude` CLI, for task groups and fold choices.

use std::{ffi::OsString, fmt::Write as _, process::Stdio, sync::Arc, time::Duration};

use pwf_application::ports::task_grouping_advisor::{
    GroupingAdviceError, GroupingCandidate, GroupingQuestion, GroupingSuggestions, SuggestedFold,
    SuggestedGroup, TaskGroupingAdvisor,
};
use pwf_models::session::AgentModel;
use serde::Deserialize;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

/// The advisor's only instructions; no CLAUDE.md, settings, tools, or MCP servers load.
const INSTRUCTIONS: &str = include_str!("task_grouping_advisor.md");
const ADVICE_TIMEOUT: Duration = Duration::from_secs(120);
/// Disables extended thinking so the model answers directly.
const SETTINGS: &str = r#"{"alwaysThinkingEnabled":false}"#;
/// Candidates that would grow the prompt beyond this many bytes are left out.
const PROMPT_BYTES_MAX: usize = 96 * 1024;
const ANSWER_BYTES_MAX: usize = 256 * 1024;
const CONCURRENT_ADVICE_MAX: usize = 2;

/// Runs a fast, non-reasoning Claude model as a one-shot grouping advisor.
#[derive(Debug, Clone)]
pub struct ClaudeTaskGroupingAdvisor {
    program: OsString,
    permits: Arc<tokio::sync::Semaphore>,
}

impl Default for ClaudeTaskGroupingAdvisor {
    fn default() -> Self {
        Self {
            program: OsString::from("claude"),
            permits: Arc::new(tokio::sync::Semaphore::new(CONCURRENT_ADVICE_MAX)),
        }
    }
}

impl TaskGroupingAdvisor for ClaudeTaskGroupingAdvisor {
    async fn suggest(
        &self,
        model: &AgentModel,
        question: &GroupingQuestion,
    ) -> Result<GroupingSuggestions, GroupingAdviceError> {
        let _permit = self
            .permits
            .try_acquire()
            .map_err(|_| GroupingAdviceError::Busy)?;
        let prompt = prompt(question);
        let output = tokio::time::timeout(ADVICE_TIMEOUT, self.run(model, &prompt))
            .await
            .map_err(|_| GroupingAdviceError::TimedOut)??;
        parse_answer(&output)
    }
}

impl ClaudeTaskGroupingAdvisor {
    async fn run(&self, model: &AgentModel, prompt: &str) -> Result<String, GroupingAdviceError> {
        let failed =
            |source: std::io::Error| GroupingAdviceError::Failed(anyhow::Error::new(source));
        let mut child = tokio::process::Command::new(&self.program)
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
            .args(["--system-prompt", INSTRUCTIONS, "--output-format", "text"])
            // Keeps the advisor clear of any project the server runs in.
            .current_dir(std::env::temp_dir())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(failed)?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(prompt.as_bytes()).await.map_err(failed)?;
        }
        let mut output = Vec::new();
        if let Some(stdout) = child.stdout.take() {
            stdout
                .take(ANSWER_BYTES_MAX as u64 + 1)
                .read_to_end(&mut output)
                .await
                .map_err(failed)?;
        }
        if output.len() > ANSWER_BYTES_MAX {
            return Err(GroupingAdviceError::Failed(anyhow::anyhow!(
                "claude answer exceeded {} KiB",
                ANSWER_BYTES_MAX / 1024
            )));
        }
        let status = child.wait().await.map_err(failed)?;
        if !status.success() {
            return Err(GroupingAdviceError::Failed(anyhow::anyhow!(
                "claude exited with {status}"
            )));
        }
        Ok(String::from_utf8_lossy(&output).into_owned())
    }
}

/// Lists the groups and as many candidates as fit within [`PROMPT_BYTES_MAX`].
fn prompt(question: &GroupingQuestion) -> String {
    let mut prompt = String::from("Existing groups:\n");
    if question.groups.is_empty() {
        prompt.push_str("(none)\n");
    }
    for group in &question.groups {
        let _ = writeln!(prompt, "- {group}");
    }
    prompt.push_str("\nTasks:\n");
    for candidate in &question.candidates {
        let entry = candidate_entry(candidate);
        if prompt.len() + entry.len() > PROMPT_BYTES_MAX {
            break;
        }
        prompt.push_str(&entry);
    }
    prompt
}

fn candidate_entry(candidate: &GroupingCandidate) -> String {
    let title = candidate
        .title
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let mut entry = format!("{} [{}] {title}\n", candidate.id, candidate.status);
    if let Some(group) = &candidate.group {
        let _ = writeln!(entry, "  group: {group}");
    }
    if !candidate.blocked_by.is_empty() {
        let blockers: Vec<String> = candidate
            .blocked_by
            .iter()
            .map(|(id, status)| {
                format!(
                    "{id} ({})",
                    status.map_or("missing", pwf_models::task::TaskStatus::as_str)
                )
            })
            .collect();
        let _ = writeln!(entry, "  blocked_by: {}", blockers.join(", "));
    }
    if candidate.needs_fold_choice {
        entry.push_str("  fold choice needed\n");
    }
    if !candidate.excerpt.is_empty() {
        let _ = writeln!(entry, "  excerpt: {}", candidate.excerpt);
    }
    entry
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Answer {
    folds: Vec<AnswerFold>,
    groups: Vec<AnswerGroup>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct AnswerFold {
    task: String,
    choice: String,
    reason: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct AnswerGroup {
    name: String,
    parent: Option<String>,
    members: Vec<String>,
    reason: String,
}

/// Reads the outermost JSON object of the answer, tolerating surrounding prose or fences.
fn parse_answer(output: &str) -> Result<GroupingSuggestions, GroupingAdviceError> {
    let invalid = |reason: String| GroupingAdviceError::Failed(anyhow::anyhow!(reason));
    let (Some(start), Some(end)) = (output.find('{'), output.rfind('}')) else {
        return Err(invalid("claude answer holds no JSON object".to_string()));
    };
    if end < start {
        return Err(invalid("claude answer holds no JSON object".to_string()));
    }
    let answer: Answer = serde_json::from_str(&output[start..=end])
        .map_err(|error| invalid(format!("claude answer is not the requested JSON: {error}")))?;
    Ok(GroupingSuggestions {
        folds: answer
            .folds
            .into_iter()
            .map(|fold| SuggestedFold {
                task: fold.task,
                choice: fold.choice,
                reason: fold.reason,
            })
            .collect(),
        groups: answer
            .groups
            .into_iter()
            .map(|group| SuggestedGroup {
                name: group.name,
                parent: group.parent,
                members: group.members,
                reason: group.reason,
            })
            .collect(),
    })
}

#[cfg(test)]
mod tests {
    use pwf_models::task::{TaskId, TaskStatus};

    use super::*;

    fn candidate(id: &str) -> GroupingCandidate {
        GroupingCandidate {
            id: TaskId::try_new(id).unwrap(),
            title: "Write   the\nrelease notes".into(),
            status: TaskStatus::Active,
            group: None,
            blocked_by: Vec::new(),
            needs_fold_choice: false,
            excerpt: String::new(),
        }
    }

    #[test]
    fn prompts_describe_groups_blockers_and_fold_needs() {
        let question = GroupingQuestion {
            groups: vec!["release_prep/docs".parse().unwrap()],
            candidates: vec![
                GroupingCandidate {
                    group: Some("release_prep".parse().unwrap()),
                    blocked_by: vec![
                        (
                            TaskId::try_new("FOO-0001").unwrap(),
                            Some(TaskStatus::Active),
                        ),
                        (TaskId::try_new("FOO-0009").unwrap(), None),
                    ],
                    needs_fold_choice: true,
                    excerpt: "## Goals - ship".into(),
                    ..candidate("FOO-0002")
                },
                candidate("FOO-0003"),
            ],
        };
        assert_eq!(
            prompt(&question),
            "Existing groups:\n- release_prep/docs\n\nTasks:\n\
             FOO-0002 [active] Write the release notes\n  group: release_prep\n  \
             blocked_by: FOO-0001 (active), FOO-0009 (missing)\n  fold choice needed\n  \
             excerpt: ## Goals - ship\n\
             FOO-0003 [active] Write the release notes\n"
        );
    }

    #[test]
    fn prompts_stop_adding_candidates_at_the_size_bound() {
        let candidates: Vec<GroupingCandidate> = (1..=999)
            .map(|number| GroupingCandidate {
                excerpt: "x".repeat(400),
                ..candidate(&format!("FOO-{number:04}"))
            })
            .collect();
        let prompt = prompt(&GroupingQuestion {
            groups: Vec::new(),
            candidates,
        });
        assert!(prompt.len() <= PROMPT_BYTES_MAX);
        assert!(prompt.contains("FOO-0001 "));
        assert!(!prompt.contains("FOO-0999 "));
    }

    #[test]
    fn answers_parse_the_outer_json_object_and_reject_prose() {
        let parsed = parse_answer(
            "```json\n{\"folds\":[{\"task\":\"FOO-0002\",\"choice\":\"followup\",\"reason\":\"next step\"}],\
             \"groups\":[{\"name\":\"release_prep\",\"members\":[\"FOO-0003\"],\"reason\":\"same release\"}]}\n```",
        )
        .unwrap();
        assert_eq!(parsed.folds[0].task, "FOO-0002");
        assert_eq!(parsed.groups[0].parent, None);
        assert_eq!(parsed.groups[0].members, ["FOO-0003"]);
        assert!(matches!(
            parse_answer("nothing fits"),
            Err(GroupingAdviceError::Failed(_))
        ));
        assert!(matches!(
            parse_answer("{\"folds\": 3}"),
            Err(GroupingAdviceError::Failed(_))
        ));
    }

    #[cfg(unix)]
    fn fake_claude(directory: &tempfile::TempDir, script: &str) -> ClaudeTaskGroupingAdvisor {
        use std::os::unix::fs::PermissionsExt as _;

        let program = directory.path().join("claude");
        std::fs::write(&program, script).unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        ClaudeTaskGroupingAdvisor {
            program: program.into_os_string(),
            ..Default::default()
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn advisors_return_parsed_answers_from_the_model_program() {
        let directory = tempfile::tempdir().unwrap();
        let prompt_copy = directory.path().join("prompt.txt");
        let advisor = fake_claude(
            &directory,
            &format!(
                "#!/bin/sh\ncat > '{}'\necho '{{\"folds\":[],\"groups\":[{{\"name\":\"docs\",\"members\":[\"FOO-0003\"],\"reason\":\"r\"}}]}}'\n",
                prompt_copy.display()
            ),
        );
        let question = GroupingQuestion {
            groups: Vec::new(),
            candidates: vec![candidate("FOO-0003")],
        };
        let suggestions = advisor
            .suggest(&"test-model".parse().unwrap(), &question)
            .await
            .unwrap();
        assert_eq!(suggestions.groups[0].name, "docs");
        assert_eq!(
            std::fs::read_to_string(prompt_copy).unwrap(),
            prompt(&question)
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn advisors_report_failures_and_their_concurrency_cap() {
        let directory = tempfile::tempdir().unwrap();
        let advisor = fake_claude(&directory, "#!/bin/sh\ncat >/dev/null\nexit 2\n");
        let question = GroupingQuestion {
            groups: Vec::new(),
            candidates: vec![candidate("FOO-0003")],
        };
        let model: AgentModel = "test-model".parse().unwrap();
        assert!(matches!(
            advisor.suggest(&model, &question).await,
            Err(GroupingAdviceError::Failed(_))
        ));
        let _held: Vec<_> = (0..CONCURRENT_ADVICE_MAX)
            .map(|_| advisor.permits.clone().try_acquire_owned().unwrap())
            .collect();
        assert!(matches!(
            advisor.suggest(&model, &question).await,
            Err(GroupingAdviceError::Busy)
        ));
    }
}
