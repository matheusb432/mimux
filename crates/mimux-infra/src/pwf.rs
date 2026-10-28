//! pwf tasks, read through the installed `pwf` command.

use std::{path::PathBuf, sync::Arc, time::Duration};

use anyhow::Context as _;
use mimux_application::ports::{TaskTracker, TrackedTask};
use mimux_models::agents::AgentTaskId;
use serde::Deserialize;

use crate::tmux::activity::run_inspection;

/// Bounds one `pwf` command, which may start pwf's own server.
const PWF_COMMAND_DURATION_MAX: Duration = Duration::from_secs(5);
/// pwf reports an unknown or malformed task ID with these statuses.
const PWF_TASK_MISSING_EXIT_CODES: [i32; 2] = [1, 2];

/// One task as `pwf task get --long=json` prints it.
#[derive(Deserialize)]
struct PwfTask {
    title: String,
    status: String,
    #[serde(default)]
    body: String,
}

/// Reads tasks from the user's pwf.
#[derive(Clone, Debug)]
pub struct PwfTasks {
    executable: Arc<str>,
}

impl Default for PwfTasks {
    fn default() -> Self {
        Self::at("pwf")
    }
}

impl PwfTasks {
    /// Runs `executable`, a path or a program name searched on `PATH`.
    #[must_use]
    pub fn at(executable: impl Into<Arc<str>>) -> Self {
        Self {
            executable: executable.into(),
        }
    }

    async fn task_output(&self, id: &AgentTaskId, format: &str) -> anyhow::Result<Option<Vec<u8>>> {
        let mut command = tokio::process::Command::new(self.executable.as_ref());
        command.args(["task", "get", id.as_ref(), format]);
        let output = run_inspection(command, PWF_COMMAND_DURATION_MAX)
            .await
            .with_context(|| format!("running pwf for task {id}"))?;
        if output.status.success() {
            return Ok(Some(output.stdout));
        }
        if output
            .status
            .code()
            .is_some_and(|code| PWF_TASK_MISSING_EXIT_CODES.contains(&code))
        {
            return Ok(None);
        }
        anyhow::bail!(
            "pwf failed with {} for task {id}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        )
    }
}

impl TaskTracker for PwfTasks {
    async fn task(&self, id: &AgentTaskId) -> anyhow::Result<Option<TrackedTask>> {
        let Some(stdout) = self.task_output(id, "--long=json").await? else {
            return Ok(None);
        };
        let task: PwfTask = serde_json::from_slice(&stdout)
            .with_context(|| format!("pwf printed an unreadable task {id}"))?;
        Ok(Some(TrackedTask {
            title: task.title,
            status: task.status,
            body: task.body,
        }))
    }
    async fn task_path(&self, id: &AgentTaskId) -> anyhow::Result<Option<PathBuf>> {
        let Some(stdout) = self.task_output(id, "--path").await? else {
            return Ok(None);
        };
        let path = String::from_utf8(stdout).context("pwf printed a non-UTF-8 task path")?;
        let path = PathBuf::from(path.trim());
        anyhow::ensure!(
            path.is_absolute(),
            "pwf printed a relative task path for {id}"
        );
        Ok(Some(path))
    }
}

#[cfg(all(test, unix))]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use super::*;
    use crate::multiplexer::tests::fixture_executable;

    fn id() -> AgentTaskId {
        AgentTaskId::try_new("MUX-0290".to_owned()).unwrap()
    }

    #[tokio::test]
    async fn tasks_and_paths_come_from_pwf() {
        let (_directory, executable) = fixture_executable(
            "pwf",
            r#"case "$4" in
  --long=json) printf '{"id":"%s","title":"agents: report","status":"active","body":"Goals","tags":[]}' "$3" ;;
  --path) printf '/tasks/%s.md\n' "$3" ;;
esac"#,
        );
        let tasks = PwfTasks::at(executable);
        assert_eq!(
            tasks.task(&id()).await.unwrap(),
            Some(TrackedTask {
                title: "agents: report".to_owned(),
                status: "active".to_owned(),
                body: "Goals".to_owned(),
            })
        );
        assert_eq!(
            tasks.task_path(&id()).await.unwrap(),
            Some(PathBuf::from("/tasks/MUX-0290.md"))
        );
    }

    #[tokio::test]
    async fn unknown_tasks_are_missing_and_other_failures_are_errors() {
        let (_directory, missing) =
            fixture_executable("pwf", "echo 'error: Task not found' >&2\nexit 1");
        assert_eq!(PwfTasks::at(missing).task(&id()).await.unwrap(), None);
        let (_directory, broken) = fixture_executable("pwf", "echo 'server down' >&2\nexit 9");
        let error = PwfTasks::at(broken).task(&id()).await.unwrap_err();
        assert!(error.to_string().contains("server down"), "{error:#}");
    }
}
