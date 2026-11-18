use anstyle::{AnsiColor, Color, Style};
use pwf_client::pb;
use pwf_models::{
    settings::{TaskStatusColors, UserSettings},
    task::TaskStatus,
};

use crate::render::{paint, rgb_color};

pub(in crate::task) fn render_task_summary(
    identifier: &str,
    title: &str,
    status: pb::TaskStatus,
    running: bool,
    status_visible: bool,
    settings: &UserSettings,
    color_on: bool,
) -> String {
    // Plain output is a raw-text contract; Markdown emphasis is reserved for ANSI rendering.
    let task_status_colors = settings.task_status_colors();
    let separator = settings.task_title_separator();
    let identifier =
        render_task_identifier(identifier, status, running, task_status_colors, color_on);
    if !status_visible {
        return format!("{identifier}{separator}{title}");
    }
    format!(
        "{identifier} [{}]{separator}{title}",
        render_status(status, task_status_colors, color_on)
    )
}

/// Renders a blocked task's summary faint with SGR 2; the identifier keeps its status or running
/// color. Used only with styling on, where plain output marks blocked tasks in text instead.
pub(in crate::task) fn render_blocked_task_summary(
    identifier: &str,
    title: &str,
    status: pb::TaskStatus,
    running: bool,
    settings: &UserSettings,
) -> String {
    let task_status_colors = settings.task_status_colors();
    let color: Color = if running {
        rgb_color(task_status_colors.running()).into()
    } else {
        task_status_color(status, task_status_colors)
    };
    let faint = Style::new().dimmed().italic();
    let identifier_style = faint.fg_color(Some(color));
    format!(
        "{}{identifier}{}{faint}{}{title}{faint:#}",
        identifier_style.render(),
        identifier_style.render_reset(),
        settings.task_title_separator(),
    )
}

pub(in crate::task) fn render_status(
    status: pb::TaskStatus,
    task_status_colors: TaskStatusColors,
    color_on: bool,
) -> String {
    let text = match status {
        pb::TaskStatus::Active => "active",
        pb::TaskStatus::Done => "done",
        pb::TaskStatus::Backlog => "backlog",
        pb::TaskStatus::Cancelled => "cancelled",
        pb::TaskStatus::Unspecified => "unspecified",
    };
    if !color_on {
        return text.to_string();
    }
    paint(text, task_status_color(status, task_status_colors), true)
}

pub(in crate::task) fn render_task_identifier(
    identifier: &str,
    status: pb::TaskStatus,
    running: bool,
    task_status_colors: TaskStatusColors,
    color_on: bool,
) -> String {
    if running && color_on {
        return paint(
            identifier,
            rgb_color(task_status_colors.running()),
            color_on,
        );
    }
    render_task_identifier_with_status(
        identifier,
        LifecycleStatus::from(status),
        task_status_colors,
        color_on,
    )
}

pub(in crate::task) fn render_domain_task_identifier(
    identifier: &str,
    status: TaskStatus,
    task_status_colors: TaskStatusColors,
    color_on: bool,
) -> String {
    render_task_identifier_with_status(
        identifier,
        LifecycleStatus::from(status),
        task_status_colors,
        color_on,
    )
}

fn render_task_identifier_with_status(
    identifier: &str,
    status: LifecycleStatus,
    task_status_colors: TaskStatusColors,
    color_on: bool,
) -> String {
    if !color_on {
        return identifier.to_string();
    }
    paint(
        identifier,
        lifecycle_status_color(status, task_status_colors),
        true,
    )
}

fn task_status_color(status: pb::TaskStatus, task_status_colors: TaskStatusColors) -> Color {
    lifecycle_status_color(status.into(), task_status_colors)
}

fn lifecycle_status_color(status: LifecycleStatus, task_status_colors: TaskStatusColors) -> Color {
    match status {
        LifecycleStatus::Active => rgb_color(task_status_colors.active()).into(),
        LifecycleStatus::Done => rgb_color(task_status_colors.done()).into(),
        LifecycleStatus::Backlog => rgb_color(task_status_colors.backlog()).into(),
        LifecycleStatus::Cancelled => rgb_color(task_status_colors.cancelled()).into(),
        LifecycleStatus::Unspecified => AnsiColor::Yellow.into(),
    }
}

#[derive(Clone, Copy)]
enum LifecycleStatus {
    Active,
    Done,
    Backlog,
    Cancelled,
    Unspecified,
}

impl From<pb::TaskStatus> for LifecycleStatus {
    fn from(status: pb::TaskStatus) -> Self {
        match status {
            pb::TaskStatus::Active => Self::Active,
            pb::TaskStatus::Done => Self::Done,
            pb::TaskStatus::Backlog => Self::Backlog,
            pb::TaskStatus::Cancelled => Self::Cancelled,
            pb::TaskStatus::Unspecified => Self::Unspecified,
        }
    }
}

impl From<TaskStatus> for LifecycleStatus {
    fn from(status: TaskStatus) -> Self {
        match status {
            TaskStatus::Active => Self::Active,
            TaskStatus::Done => Self::Done,
            TaskStatus::Backlog => Self::Backlog,
            TaskStatus::Cancelled => Self::Cancelled,
        }
    }
}
