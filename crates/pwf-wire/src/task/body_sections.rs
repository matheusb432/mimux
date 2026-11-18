use pwf_models::{
    project::ProjectId,
    task::{TaskBody, TaskTitle},
};

/// Requests the task-body sections for a project, or the global selection when omitted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GetTaskBodySections {
    pub project_id: Option<ProjectId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskBodyItemStyle {
    Bullet,
    Numbered,
    Paragraph,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskBodySection {
    pub marker: String,
    pub header: String,
    /// Markdown ATX heading level from 1 through 6.
    pub heading_level: u8,
    pub item_style: TaskBodyItemStyle,
}

/// Names the effective preset and lists its sections in rendering order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskBodySections {
    pub preset: String,
    pub sections: Vec<TaskBodySection>,
}

/// Requests the title and body that creating a task from this shorthand would write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderTaskShorthand {
    /// Active project whose preset applies.
    pub project_id: ProjectId,
    shorthand: String,
}

impl RenderTaskShorthand {
    /// Trims the shorthand as task creation does.
    #[must_use]
    pub fn new(project_id: ProjectId, shorthand: impl Into<String>) -> Self {
        Self {
            project_id,
            shorthand: super::trim_shorthand(shorthand.into()),
        }
    }

    #[must_use]
    pub fn shorthand(&self) -> &str {
        &self.shorthand
    }
}

/// The title and rendered Markdown body of a task that shorthand would create.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedTaskShorthand {
    pub title: TaskTitle,
    pub body: TaskBody,
}
