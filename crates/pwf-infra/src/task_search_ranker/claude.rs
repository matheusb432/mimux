//! Asks a Claude model, through the `claude` CLI, which candidate tasks match a query.

use std::{collections::HashMap, ffi::OsString, process::Stdio};

use pwf_models::session::AgentModel;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

use super::RankError;

/// The ranker's only instructions; no CLAUDE.md, settings, tools, or MCP servers load.
const INSTRUCTIONS: &str = include_str!("../task_search_ranker.md");
/// Disables extended thinking so the model answers directly.
const SETTINGS: &str = r#"{"alwaysThinkingEnabled":false}"#;

/// Runs a fast, non-reasoning Claude model as a one-shot ranker.
#[derive(Debug, Clone)]
pub(super) struct ClaudeTaskSearchRanker {
    program: OsString,
}

impl Default for ClaudeTaskSearchRanker {
    fn default() -> Self {
        Self {
            program: OsString::from("claude"),
        }
    }
}

impl ClaudeTaskSearchRanker {
    /// Returns candidate IDs in the model's order, keeping only known IDs once each.
    pub(super) async fn rank(
        &self,
        model: &AgentModel,
        query: &str,
        candidates: &[(&str, &str)],
        limit: usize,
    ) -> Result<Vec<String>, RankError> {
        let mut prompt = format!("Query: {query}\nLimit: {limit}\n");
        for (id, title) in candidates {
            prompt.push_str(id);
            prompt.push(' ');
            prompt.push_str(title);
            prompt.push('\n');
        }
        let output = self.run(model, &prompt).await?;
        let chosen = chosen_ids(&output, candidates, limit);
        if chosen.is_empty() {
            return Err(RankError::NoMatches);
        }
        Ok(chosen)
    }

    async fn run(&self, model: &AgentModel, prompt: &str) -> Result<String, RankError> {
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
            // Keeps the ranker clear of any project the server runs in.
            .current_dir(std::env::temp_dir())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(RankError::Spawn)?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(prompt.as_bytes())
                .await
                .map_err(RankError::Spawn)?;
        }
        let mut output = Vec::new();
        if let Some(stdout) = child.stdout.take() {
            stdout
                .take(64 * 1024 + 1)
                .read_to_end(&mut output)
                .await
                .map_err(RankError::Spawn)?;
        }
        if output.len() > 64 * 1024 {
            return Err(RankError::AnswerTooLarge);
        }
        let status = child.wait().await.map_err(RankError::Spawn)?;
        if !status.success() {
            return Err(RankError::Failed(status));
        }
        Ok(String::from_utf8_lossy(&output).into_owned())
    }
}

fn chosen_ids(output: &str, candidates: &[(&str, &str)], limit: usize) -> Vec<String> {
    let known: HashMap<String, &str> = candidates
        .iter()
        .map(|(id, _)| (id.to_ascii_uppercase(), *id))
        .collect();
    let mut chosen = Vec::new();
    for word in output.split(|character: char| !(character.is_alphanumeric() || character == '-')) {
        if chosen.len() == limit {
            break;
        }
        if let Some(id) = known.get(&word.to_ascii_uppercase())
            && !chosen.iter().any(|chosen: &String| chosen == id)
        {
            chosen.push((*id).to_string());
        }
    }
    chosen
}

#[cfg(test)]
mod tests {
    use super::*;

    const CANDIDATES: [(&str, &str); 3] = [
        ("PWF-0001", "first"),
        ("PWF-0002", "second"),
        ("PWF-0003", "third"),
    ];

    #[test]
    fn answers_keep_known_ids_once_in_order_up_to_the_limit() {
        assert_eq!(
            chosen_ids(
                "1. pwf-0003\n- PWF-9999\nPWF-0001 PWF-0003\nPWF-0002",
                &CANDIDATES,
                2
            ),
            ["PWF-0003", "PWF-0001"]
        );
        assert_eq!(
            chosen_ids("none are relevant", &CANDIDATES, 5),
            Vec::<String>::new()
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn rankers_report_failures_instead_of_answers() {
        use std::os::unix::fs::PermissionsExt as _;

        let directory = tempfile::tempdir().unwrap();
        let program = directory.path().join("claude");
        std::fs::write(&program, "#!/bin/sh\ncat >/dev/null\nexit 2\n").unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let ranker = ClaudeTaskSearchRanker {
            program: program.into_os_string(),
        };
        assert!(matches!(
            ranker
                .rank(&"test-model".parse().unwrap(), "query", &CANDIDATES, 5)
                .await,
            Err(RankError::Failed(_))
        ));
    }
}
