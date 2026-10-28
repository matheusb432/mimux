use std::path::PathBuf;

use mimux_models::agents::AgentTaskId;
use thiserror::Error;

use crate::ports::TaskTracker;

/// Bounds the body a client reads.
const TASK_BODY_CHARS_MAX: usize = 64 * 1024;
const TASK_BODY_TRUNCATED_NOTE: &str = "\n\n… (open the task file for the rest)";

#[derive(Debug)]
pub struct GetAgentTask {
    pub id: AgentTaskId,
}

#[derive(Debug, Eq, PartialEq)]
pub struct AgentTaskDetails {
    pub title: String,
    pub status: String,
    /// The task's body, cut at its bound with a closing note.
    pub body: String,
    pub path: PathBuf,
}

#[derive(Debug, Error)]
pub enum GetAgentTaskError {
    #[error("the task tracker does not know the task")]
    NotFound,
    #[error("the task tracker is unavailable")]
    Unavailable(#[source] anyhow::Error),
}

/// Reads a linked task from this machine's task tracker.
#[cqrsy::query]
pub async fn execute(
    query: GetAgentTask,
    tracker: &impl TaskTracker,
) -> Result<AgentTaskDetails, GetAgentTaskError> {
    let task = tracker
        .task(&query.id)
        .await
        .map_err(GetAgentTaskError::Unavailable)?
        .ok_or(GetAgentTaskError::NotFound)?;
    let path = tracker
        .task_path(&query.id)
        .await
        .map_err(GetAgentTaskError::Unavailable)?
        .ok_or(GetAgentTaskError::NotFound)?;
    Ok(AgentTaskDetails {
        title: task.title,
        status: task.status,
        body: bounded_body(task.body),
        path,
    })
}

fn bounded_body(mut body: String) -> String {
    if let Some((end, _)) = body.char_indices().nth(TASK_BODY_CHARS_MAX) {
        body.truncate(end);
        body.push_str(TASK_BODY_TRUNCATED_NOTE);
    }
    body
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{agents::get_agent_task, ports::TrackedTask};

    struct Tracker(Option<TrackedTask>);

    impl TaskTracker for Tracker {
        fn task(
            &self,
            _id: &AgentTaskId,
        ) -> impl Future<Output = anyhow::Result<Option<TrackedTask>>> + Send {
            std::future::ready(Ok(self.0.clone()))
        }

        fn task_path(
            &self,
            id: &AgentTaskId,
        ) -> impl Future<Output = anyhow::Result<Option<PathBuf>>> + Send {
            let path = self
                .0
                .as_ref()
                .map(|_| PathBuf::from(format!("/tasks/{id}.md")));
            std::future::ready(Ok(path))
        }
    }

    fn query() -> GetAgentTask {
        GetAgentTask {
            id: AgentTaskId::try_new("MUX-0290".to_owned()).unwrap(),
        }
    }

    #[tokio::test]
    async fn tasks_carry_their_bounded_body_and_file() {
        let body = "é".repeat(TASK_BODY_CHARS_MAX + 5);
        let tracker = Tracker(Some(TrackedTask {
            title: "agents".to_owned(),
            status: "active".to_owned(),
            body,
        }));
        let details = get_agent_task::execute(query(), &tracker).await.unwrap();
        assert_eq!(details.path, PathBuf::from("/tasks/MUX-0290.md"));
        assert!(details.body.ends_with(TASK_BODY_TRUNCATED_NOTE));
        assert_eq!(
            details.body.chars().count(),
            TASK_BODY_CHARS_MAX + TASK_BODY_TRUNCATED_NOTE.chars().count()
        );
    }

    #[tokio::test]
    async fn unknown_tasks_are_not_found() {
        assert!(matches!(
            get_agent_task::execute(query(), &Tracker(None)).await,
            Err(GetAgentTaskError::NotFound)
        ));
    }
}
