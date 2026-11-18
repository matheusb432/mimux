use std::fmt;

use pwf_models::{
    revision::ContentRevision,
    task::{
        BlockedBy, CommitRanges, EffortTier, PriorityTier, Task, TaskBody, TaskId, TaskStatus,
        TaskTags, TaskTimestamp, TaskTitle,
    },
};

use super::{TaskAttachments, TaskFilePath, TaskInspectionMetadata};

/// Represents the optional `blocked_by` property after infrastructure parsing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum StoredBlockedBy {
    #[default]
    Absent,
    Valid(BlockedBy),
    Malformed {
        raw: String,
        reason: String,
    },
}

impl StoredBlockedBy {
    #[must_use]
    pub fn valid(&self) -> Option<&BlockedBy> {
        match self {
            Self::Valid(blocked_by) => Some(blocked_by),
            Self::Absent | Self::Malformed { .. } => None,
        }
    }
}

/// Carries a task record with raw metadata and its backing revision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskRecord {
    pub id: TaskId,
    pub title: String,
    pub status: TaskStatus,
    pub created_at: Option<TaskTimestamp>,
    pub completed_at: Option<TaskTimestamp>,
    pub commits: Option<String>,
    /// Preserves raw `tags:` frontmatter for lazy validation by tag-filtered reads.
    pub tags: Option<RawTaskTags>,
    pub effort: Option<String>,
    pub priority: Option<String>,
    /// Carries typed or malformed `blocked_by` metadata for boundary-specific handling.
    pub blocked_by: StoredBlockedBy,
    /// Preserves the file body below frontmatter verbatim.
    pub body: String,
    /// Preserves the raw file source byte-for-byte for `pwf task get`.
    pub source: String,
    /// Stores the display path; writes relocate the record by scope and id.
    pub locator: TaskFilePath,
    /// Opaque revision of the exact persisted file bytes backing this record.
    pub revision: ContentRevision,
    /// Absent when the adapter keeps no files beside its tasks.
    pub attachments: Option<TaskAttachments>,
}

/// A stored task record with the task's group and fold choice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupedTaskRecord {
    pub record: TaskRecord,
    pub group: Option<pwf_models::task::TaskGroupPath>,
    pub fold_choice: Option<pwf_models::task::FoldChoice>,
}

/// Preserves authored task-tags frontmatter until a use case requires validation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawTaskTags(String);

impl RawTaskTags {
    #[must_use]
    pub fn into_string(self) -> String {
        self.0
    }

    #[must_use]
    pub fn new(raw: impl Into<String>) -> Self {
        Self(raw.into())
    }
}

impl AsRef<str> for RawTaskTags {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for RawTaskTags {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum TaskRecordError {
    #[error("Invalid task {field} for {id} at {path}: {source}")]
    Metadata {
        id: TaskId,
        path: TaskFilePath,
        field: &'static str,
        #[source]
        source: Box<dyn std::error::Error + Send + Sync>,
    },
    #[error("task {id} at {path} has malformed blocked_by metadata {raw:?}: {reason}")]
    BlockedBy {
        id: TaskId,
        path: TaskFilePath,
        raw: Box<str>,
        reason: Box<str>,
    },
}

impl TaskRecord {
    pub fn into_task(self) -> Result<Task, TaskRecordError> {
        let metadata = parse_metadata(
            TaskMetadataInput {
                title: self.title,
                created_at: self.created_at,
                completed_at: self.completed_at,
                commits: self.commits,
                tags: self.tags,
                effort: self.effort,
                priority: self.priority,
                blocked_by: self.blocked_by,
            },
            &self.id,
            &self.locator,
        )?;
        Ok(Task {
            id: self.id,
            title: metadata.title,
            status: self.status,
            body: TaskBody::new(self.body),
            created_at: metadata.created_at,
            completed_at: metadata.completed_at,
            commits: metadata.commits,
            tags: metadata.tags,
            effort: metadata.effort,
            priority: metadata.priority,
            blocked_by: metadata.blocked_by,
            revision: self.revision,
        })
    }

    pub fn parse_metadata(&self) -> Result<TaskInspectionMetadata, TaskRecordError> {
        parse_metadata(
            TaskMetadataInput {
                title: self.title.clone(),
                created_at: self.created_at,
                completed_at: self.completed_at,
                commits: self.commits.clone(),
                tags: self.tags.clone(),
                effort: self.effort.clone(),
                priority: self.priority.clone(),
                blocked_by: self.blocked_by.clone(),
            },
            &self.id,
            &self.locator,
        )
    }
}

struct TaskMetadataInput {
    title: String,
    created_at: Option<TaskTimestamp>,
    completed_at: Option<TaskTimestamp>,
    commits: Option<String>,
    tags: Option<RawTaskTags>,
    effort: Option<String>,
    priority: Option<String>,
    blocked_by: StoredBlockedBy,
}

fn parse_metadata(
    input: TaskMetadataInput,
    id: &TaskId,
    path: &TaskFilePath,
) -> Result<TaskInspectionMetadata, TaskRecordError> {
    let invalid =
        |field, source: Box<dyn std::error::Error + Send + Sync>| TaskRecordError::Metadata {
            id: id.clone(),
            path: path.clone(),
            field,
            source,
        };
    let title =
        TaskTitle::try_new(input.title).map_err(|error| invalid("title", Box::new(error)))?;
    let tags = input
        .tags
        .as_ref()
        .map(|raw| TaskTags::parse_frontmatter(raw.as_ref()))
        .transpose()
        .map_err(|error| invalid("tags", Box::new(error)))?;
    let effort = input
        .effort
        .as_deref()
        .map(|raw| raw.trim().parse::<EffortTier>())
        .transpose()
        .map_err(|error| invalid("effort", Box::new(error)))?;
    let priority = input
        .priority
        .as_deref()
        .map(|raw| raw.trim().parse::<PriorityTier>())
        .transpose()
        .map_err(|error| invalid("priority", Box::new(error)))?;
    let commits = input
        .commits
        .map(|raw| CommitRanges::try_new(unquote_scalar(raw)))
        .transpose()
        .map_err(|error| invalid("commits", Box::new(error)))?;
    let blocked_by = match input.blocked_by {
        StoredBlockedBy::Absent => None,
        StoredBlockedBy::Valid(value) => Some(value),
        StoredBlockedBy::Malformed { raw, reason } => {
            return Err(TaskRecordError::BlockedBy {
                id: id.clone(),
                path: path.clone(),
                raw: raw.into_boxed_str(),
                reason: reason.into_boxed_str(),
            });
        }
    };
    Ok(TaskInspectionMetadata {
        title,
        created_at: input.created_at,
        completed_at: input.completed_at,
        commits,
        tags,
        effort,
        priority,
        blocked_by,
    })
}

fn unquote_scalar(mut raw: String) -> String {
    let unquoted = raw
        .strip_prefix('"')
        .and_then(|value| value.strip_suffix('"'))
        .or_else(|| {
            raw.strip_prefix('\'')
                .and_then(|value| value.strip_suffix('\''))
        })
        .unwrap_or(&raw);
    if unquoted.len() != raw.len() {
        raw.remove(0);
        raw.pop();
    }
    raw
}
