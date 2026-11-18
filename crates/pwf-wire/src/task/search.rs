use std::collections::BTreeSet;

use pwf_models::{
    project::ProjectId,
    settings::TaskQueryLimit,
    task::{TaskGroupPath, TaskId},
};

use super::{ListDetail, ListedTask, StatusFilter};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskSearchField {
    All,
    Title,
    Body,
}

#[derive(Debug, Clone)]
pub struct TaskSearchText(String);

#[derive(Debug, thiserror::Error)]
#[error("query must contain 1 to 64 words and at most 4096 bytes")]
pub struct TaskSearchTextError;

impl TaskSearchText {
    pub fn try_new(text: String) -> Result<Self, TaskSearchTextError> {
        if text.len() > 4096 || !(1..=64).contains(&text.split_whitespace().count()) {
            return Err(TaskSearchTextError);
        }
        Ok(Self(text))
    }
}

impl AsRef<str> for TaskSearchText {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

#[derive(Debug)]
pub enum TaskSearchScope {
    AllProjects,
    Project {
        id: ProjectId,
        group: Option<TaskGroupPath>,
    },
}

#[derive(Debug)]
pub struct SearchTasks {
    pub text: TaskSearchText,
    pub field: TaskSearchField,
    pub scope: TaskSearchScope,
    pub status: StatusFilter,
    pub limit: Option<TaskQueryLimit>,
    pub detail: ListDetail,
    pub task_ids: Option<BTreeSet<TaskId>>,
}

pub struct FoundTask {
    pub task: ListedTask,
    pub indices: Vec<u32>,
}

pub struct SearchResults {
    pub found: Vec<FoundTask>,
    pub hidden: usize,
}
