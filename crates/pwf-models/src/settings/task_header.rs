/// A field explicitly included in interactive task headers. IDs are always visible.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TaskHeaderField {
    Title,
    Path,
    Status,
    Priority,
    Effort,
    Tags,
    Commits,
    BlockedBy,
    Created,
    Completed,
}

impl TaskHeaderField {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Title => "title",
            Self::Path => "path",
            Self::Status => "status",
            Self::Priority => "priority",
            Self::Effort => "effort",
            Self::Tags => "tags",
            Self::Commits => "commits",
            Self::BlockedBy => "blocked_by",
            Self::Created => "created",
            Self::Completed => "completed",
        }
    }
}

/// Ordered, inclusive projection; an empty selection shows only the task ID.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TaskHeaderFields(Vec<TaskHeaderField>);

impl TaskHeaderFields {
    pub fn try_new(fields: Vec<TaskHeaderField>) -> Result<Self, TaskHeaderFieldsError> {
        for (index, field) in fields.iter().enumerate() {
            if fields[..index].contains(field) {
                return Err(TaskHeaderFieldsError(*field));
            }
        }
        Ok(Self(fields))
    }

    #[must_use]
    pub fn as_slice(&self) -> &[TaskHeaderField] {
        &self.0
    }
}

impl Default for TaskHeaderFields {
    fn default() -> Self {
        Self(vec![
            TaskHeaderField::Title,
            TaskHeaderField::Path,
            TaskHeaderField::Priority,
            TaskHeaderField::Effort,
            TaskHeaderField::Tags,
            TaskHeaderField::Commits,
            TaskHeaderField::BlockedBy,
            TaskHeaderField::Completed,
            TaskHeaderField::Created,
        ])
    }
}

#[derive(Debug, thiserror::Error)]
#[error("duplicate task header field {0:?}")]
pub struct TaskHeaderFieldsError(TaskHeaderField);

impl std::str::FromStr for TaskHeaderField {
    type Err = TaskHeaderFieldError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "title" => Ok(Self::Title),
            "path" => Ok(Self::Path),
            "status" => Ok(Self::Status),
            "priority" => Ok(Self::Priority),
            "effort" => Ok(Self::Effort),
            "tags" => Ok(Self::Tags),
            "commits" => Ok(Self::Commits),
            "blocked_by" => Ok(Self::BlockedBy),
            "created" => Ok(Self::Created),
            "completed" => Ok(Self::Completed),
            _ => Err(TaskHeaderFieldError(value.to_string())),
        }
    }
}

#[derive(Debug, thiserror::Error)]
#[error(
    "unknown task header field {0:?}; expected title, path, status, priority, effort, tags, commits, blocked_by, created, or completed"
)]
pub struct TaskHeaderFieldError(String);
