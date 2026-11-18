use std::fmt::Write;

use pwf_client::pb::{
    BlockedByResolutionKind, BlockedByStatus, ListTasksResponse, ListedTask, TaskIssue,
    TaskIssueKind, TaskListGroupRow, TaskListRow, TaskListTaskRow, TaskStatus, TaskStatusFilter,
    task_list_row,
};
use pwf_models::settings::{RgbColor, UserSettings, task_group_color};

use super::{render_task_summary, task_summary::render_blocked_task_summary};
use crate::render::{paint, rgb_color};

pub(in crate::task) fn render_list(
    result: &ListTasksResponse,
    location: &str,
    settings: &UserSettings,
    on: bool,
) -> String {
    let status_filter =
        TaskStatusFilter::try_from(result.status_filter).unwrap_or(TaskStatusFilter::Unspecified);
    if result.tasks.is_empty() && result.rows.is_empty() {
        return match status_filter {
            TaskStatusFilter::Active => {
                format!("No active task bodies found in {location}.\n")
            }
            TaskStatusFilter::Backlog => {
                format!("No task bodies with status backlog found in {location}.\n")
            }
            TaskStatusFilter::Done => {
                format!("No task bodies with status done found in {location}.\n")
            }
            TaskStatusFilter::Cancelled => {
                format!("No task bodies with status cancelled found in {location}.\n")
            }
            TaskStatusFilter::All | TaskStatusFilter::Unspecified => {
                format!("No task bodies found in {location}.\n")
            }
        };
    }

    let lines = ListLines {
        status_filter,
        settings,
        on,
        leaf_gutter: if result.rows.iter().any(has_fold_marker) {
            ListLines::LEAF_GUTTER
        } else {
            ""
        },
    };
    let mut rendered = Vec::new();
    for task in &result.tasks {
        rendered.push(lines.task(task, true, ""));
    }
    let mut containers = Vec::new();
    for row in &result.rows {
        lines.row(&mut rendered, row, &mut containers);
    }
    let mut out = rendered.join("\n");
    if result.hidden > 0 {
        if !out.ends_with('\n') {
            out.push('\n');
        }
        let _ = write!(
            out,
            "... and {} more; use '--all' to list everything",
            result.hidden
        );
    }
    out
}

/// Whether a top-level row starts with `⏵` or `⏷`; rows nested deeper sit below one that does.
fn has_fold_marker(row: &TaskListRow) -> bool {
    match &row.row {
        Some(task_list_row::Row::Task(row)) => row.dependent_count > 0,
        Some(task_list_row::Row::Group(_)) => true,
        None => false,
    }
}

/// Renders short list lines: flat tasks, folded rows, and expanded trees indented by depth.
struct ListLines<'a> {
    status_filter: TaskStatusFilter,
    settings: &'a UserSettings,
    on: bool,
    /// [`Self::LEAF_GUTTER`] when some row shows a fold marker, so identifiers align; otherwise
    /// empty, leaving unfolded listings unchanged.
    leaf_gutter: &'static str,
}

impl ListLines<'_> {
    /// Fills the column a fold marker takes.
    const LEAF_GUTTER: &'static str = "  ";

    /// `containers` holds each enclosing row's group color, or `None` for an enclosing blocker.
    fn row(
        &self,
        out: &mut Vec<String>,
        row: &TaskListRow,
        containers: &mut Vec<Option<RgbColor>>,
    ) {
        match &row.row {
            Some(task_list_row::Row::Task(row)) => self.task_row(out, row, containers),
            Some(task_list_row::Row::Group(group)) => self.group_row(out, group, containers),
            None => {}
        }
    }

    /// Two columns per enclosing row: a group's colored stripe on terminals, otherwise spaces.
    fn indent(&self, containers: &[Option<RgbColor>]) -> String {
        containers
            .iter()
            .map(|container| match container {
                Some(color) if self.on => {
                    let style = anstyle::Style::new().fg_color(Some(rgb_color(*color).into()));
                    format!("{}▎{} ", style.render(), style.render_reset())
                }
                _ => "  ".to_string(),
            })
            .collect()
    }

    fn task_row(
        &self,
        out: &mut Vec<String>,
        row: &TaskListTaskRow,
        containers: &mut Vec<Option<RgbColor>>,
    ) {
        let Some(task) = row.task.as_ref() else {
            return;
        };
        let indent = self.indent(containers);
        if row.dependent_count == 0 {
            out.push(format!(
                "{indent}{}{}",
                self.leaf_gutter,
                self.task(task, true, "")
            ));
        } else if row.dependents.is_empty() {
            let count = format!(" (+{} blocked)", row.dependent_count);
            out.push(format!("{indent}⏵ {}", self.task(task, true, &count)));
        } else {
            out.push(format!("{indent}⏷ {}", self.task(task, true, "")));
            containers.push(None);
            for dependent in &row.dependents {
                self.task_row(out, dependent, containers);
            }
            containers.pop();
        }
    }

    fn group_row(
        &self,
        out: &mut Vec<String>,
        group: &TaskListGroupRow,
        containers: &mut Vec<Option<RgbColor>>,
    ) {
        let indent = self.indent(containers);
        let label = if containers.is_empty() {
            group.path.as_str()
        } else {
            group.path.rsplit('/').next().unwrap_or(&group.path)
        };
        let color = task_group_color(&group.path);
        let painted = |text: &str| {
            if self.on {
                let style = anstyle::Style::new().fg_color(Some(rgb_color(color).into()));
                format!("{}{text}{}", style.render(), style.render_reset())
            } else {
                text.to_string()
            }
        };
        let label = if self.on {
            paint(label, rgb_color(color), true)
        } else {
            label.to_string()
        };
        if group.members.is_empty() {
            let representative = group
                .representative
                .as_ref()
                .map_or_default(|task| self.task(task, false, ""));
            out.push(format!(
                "{indent}{} {label} ({})  {representative}",
                painted("⏵"),
                group.member_count
            ));
            return;
        }
        out.push(format!(
            "{indent}{} {label} ({})",
            painted("⏷"),
            group.member_count
        ));
        containers.push(Some(color));
        for member in &group.members {
            self.row(out, member, containers);
        }
        containers.pop();
    }

    /// One task's summary; blocked tasks render faint and italic, or with a ` (blocked)` mark when
    /// plain.
    fn task(&self, task: &ListedTask, padded: bool, suffix: &str) -> String {
        let status = TaskStatus::try_from(task.status).unwrap_or(TaskStatus::Unspecified);
        let identifier = if padded {
            format!("{:<9}", task.id)
        } else {
            task.id.clone()
        };
        let status_visible = self.status_filter == TaskStatusFilter::All && !self.on;
        let title = format!("{}{suffix}", task.heading);
        let mut out = if task.blocked && self.on {
            render_blocked_task_summary(
                &identifier,
                &title,
                status,
                task.claim.is_some(),
                self.settings,
            )
        } else {
            render_task_summary(
                &identifier,
                &title,
                status,
                task.claim.is_some(),
                status_visible,
                self.settings,
                self.on,
            )
        };
        if task.blocked && !self.on {
            out.push_str(" (blocked)");
        }
        if let Some(claim) = &task.claim {
            let marker = format!("(running: {})", super::claim_label(claim));
            let marker = if self.on {
                crate::render::paint(
                    &marker,
                    crate::render::rgb_color(self.settings.task_status_colors().running()),
                    true,
                )
            } else {
                marker
            };
            let _ = write!(out, " {marker}");
        }
        out
    }
}

pub(super) fn blocked_by_status_summary(statuses: &[BlockedByStatus]) -> String {
    let mut summary = String::new();
    for (index, blocked_by) in statuses.iter().enumerate() {
        if index > 0 {
            summary.push_str(", ");
        }
        summary.push_str(&blocked_by.id);
        summary.push_str(" (");
        match BlockedByResolutionKind::try_from(blocked_by.resolution).ok() {
            Some(BlockedByResolutionKind::Found) => summary.push_str(
                blocked_by
                    .status
                    .map_or("unspecified", crate::render::task_status_name),
            ),
            Some(BlockedByResolutionKind::Missing) => summary.push_str("missing"),
            Some(BlockedByResolutionKind::Unavailable) => {
                summary.push_str("unavailable: ");
                summary.push_str(
                    &blocked_by
                        .reason
                        .as_deref()
                        .unwrap_or("unknown")
                        .replace(['\r', '\n'], " "),
                );
            }
            Some(BlockedByResolutionKind::Unspecified) | None => {
                summary.push_str("unavailable: invalid status");
            }
        }
        summary.push(')');
    }
    summary
}

pub(super) fn diagnostics(task: &ListedTask) -> String {
    let mut output = String::new();
    for issue in &task.blocked_by_issues {
        let _ = writeln!(
            output,
            "Issue: Malformed blocked_by metadata {:?} in {}: {}",
            issue.raw, issue.path, issue.reason
        );
    }
    if TaskStatus::try_from(task.status).ok() == Some(TaskStatus::Active) {
        if !task.launch_issues.is_empty() {
            for issue in &task.launch_issues {
                let _ = writeln!(output, "Issue: {}", launch_issue(*issue));
            }
            let _ = writeln!(output, "Fix: edit {}", task.file_path);
        } else if !task.blocked_by_issues.is_empty()
            || task.blocked_by_statuses.iter().any(blocked_by_is_warning)
        {
            output.push_str("Launch: READY WITH WARNINGS\n");
        }
    }
    output
}

fn blocked_by_is_warning(blocked_by: &BlockedByStatus) -> bool {
    BlockedByResolutionKind::try_from(blocked_by.resolution).ok()
        != Some(BlockedByResolutionKind::Found)
        || blocked_by
            .status
            .and_then(|status| TaskStatus::try_from(status).ok())
            != Some(TaskStatus::Done)
}

fn launch_issue(issue: TaskIssue) -> &'static str {
    match TaskIssueKind::try_from(issue.kind).ok() {
        Some(TaskIssueKind::PlaceholderBody) => {
            "Body is a placeholder; define a real body before launching."
        }
        Some(TaskIssueKind::Unspecified) | None => "Invalid launch issue from server.",
    }
}

#[cfg(test)]
mod tests {
    use pwf_models::settings::{NoteStatusColors, ProjectStatusColors, RgbColor, TaskStatusColors};

    use super::*;
    use crate::test_style::{assert_plain, color_rgb};

    fn sample_task() -> ListedTask {
        ListedTask {
            id: "FOO-0001".to_string(),
            project: "foo".to_string(),
            status: TaskStatus::Active as i32,
            heading: "sample task".to_string(),
            body: String::new(),
            project_path: Some("/project".to_string()),
            file_path: "FOO-0001.md".to_string(),
            launch_issues: Vec::new(),

            blocked_by: Vec::new(),
            blocked_by_statuses: Vec::new(),
            blocked_by_issues: Vec::new(),
            effort: None,
            raw_tags: None,
            created: None,
            priority: None,
            ..Default::default()
        }
    }

    fn render_task_for_filter(
        task: &ListedTask,
        status_filter: TaskStatusFilter,
        on: bool,
    ) -> String {
        ListLines {
            status_filter,
            settings: &UserSettings::default(),
            on,
            leaf_gutter: "",
        }
        .task(task, true, "")
    }

    #[test]
    fn all_status_short_lines_place_plain_lifecycle_after_the_identifier() {
        for (status, expected) in [
            (TaskStatus::Active, "FOO-0001  [active] :: sample task"),
            (TaskStatus::Done, "FOO-0001  [done] :: sample task"),
            (TaskStatus::Backlog, "FOO-0001  [backlog] :: sample task"),
            (
                TaskStatus::Cancelled,
                "FOO-0001  [cancelled] :: sample task",
            ),
        ] {
            let mut task = sample_task();
            task.status = status as i32;
            let output = render_task_for_filter(&task, TaskStatusFilter::All, false);
            assert_eq!(output, expected);
            assert_plain(&output);
        }
    }

    #[test]
    fn all_status_short_lines_color_identifiers_by_lifecycle() {
        for (status, color) in [
            (TaskStatus::Active, color_rgb(100, 149, 237)),
            (TaskStatus::Done, color_rgb(163, 230, 53)),
            (TaskStatus::Backlog, color_rgb(234, 179, 8)),
            (TaskStatus::Cancelled, color_rgb(255, 107, 138)),
        ] {
            let mut task = sample_task();
            task.status = status as i32;
            let output = render_task_for_filter(&task, TaskStatusFilter::All, true);
            assert!(
                output.contains(&format!("{color}FOO-0001 {color:#}")),
                "{output:?}"
            );
        }
    }

    #[test]
    fn exact_active_status_short_line_uses_the_default_active_color() {
        let output = render_task_for_filter(&sample_task(), TaskStatusFilter::Active, true);

        assert_eq!(
            output,
            format!(
                "{blue}FOO-0001 {blue:#} :: sample task",
                blue = color_rgb(100, 149, 237)
            )
        );
    }

    #[test]
    fn configured_lifecycle_colors_apply_to_identifiers_without_status_tags() {
        let colors = TaskStatusColors::new(
            Some(RgbColor::new(1, 2, 3)),
            Some(RgbColor::new(4, 5, 6)),
            Some(RgbColor::new(7, 8, 9)),
            Some(RgbColor::new(10, 11, 12)),
        );
        let settings = UserSettings::new(
            colors,
            ProjectStatusColors::default(),
            NoteStatusColors::default(),
            pwf_models::task::PriorityTier::Medium,
            pwf_models::task::order::OrderSpec::default(),
        );
        for (status, color) in [
            (TaskStatus::Active, RgbColor::new(1, 2, 3)),
            (TaskStatus::Done, RgbColor::new(4, 5, 6)),
            (TaskStatus::Cancelled, RgbColor::new(7, 8, 9)),
            (TaskStatus::Backlog, RgbColor::new(10, 11, 12)),
        ] {
            let mut task = sample_task();
            task.status = status as i32;
            let output = ListLines {
                status_filter: TaskStatusFilter::All,
                settings: &settings,
                on: true,
                leaf_gutter: "",
            }
            .task(&task, true, "");
            let style = color_rgb(color.red(), color.green(), color.blue());
            assert!(output.contains(&format!("{style}FOO-0001 {style:#}")));
            assert!(!output.contains(crate::render::task_status_name(status as i32)));
        }
    }

    #[test]
    fn exact_status_short_lines_pad_the_identifier() {
        let output = render_task_for_filter(&sample_task(), TaskStatusFilter::Active, false);
        assert_eq!(output, "FOO-0001  :: sample task");
    }

    fn listed(id: &str, blocked: bool) -> ListedTask {
        ListedTask {
            id: id.to_string(),
            blocked,
            ..sample_task()
        }
    }

    fn task_row(id: &str, blocked: bool, dependents: Vec<TaskListTaskRow>) -> TaskListTaskRow {
        TaskListTaskRow {
            task: Some(listed(id, blocked)),
            dependent_count: dependents
                .iter()
                .map(|dependent| dependent.dependent_count + 1)
                .sum(),
            dependents,
        }
    }

    fn row(row: task_list_row::Row) -> TaskListRow {
        TaskListRow { row: Some(row) }
    }

    fn rows_output(rows: Vec<TaskListRow>, on: bool) -> String {
        let result = ListTasksResponse {
            rows,
            status_filter: TaskStatusFilter::Active as i32,
            ..Default::default()
        };
        render_list(&result, "tasks", &UserSettings::default(), on)
    }

    #[test]
    fn folded_rows_show_counts_representatives_and_plain_blocked_marks() {
        let output = rows_output(
            vec![
                row(task_list_row::Row::Task(TaskListTaskRow {
                    dependent_count: 2,
                    ..task_row("FOO-0001", false, Vec::new())
                })),
                row(task_list_row::Row::Group(TaskListGroupRow {
                    path: "release_prep".to_string(),
                    member_count: 3,
                    representative: Some(listed("FOO-0005", false)),
                    members: Vec::new(),
                })),
                row(task_list_row::Row::Task(task_row(
                    "FOO-0003",
                    true,
                    Vec::new(),
                ))),
            ],
            false,
        );
        assert_eq!(
            output,
            "⏵ FOO-0001  :: sample task (+2 blocked)\n\
             ⏵ release_prep (3)  FOO-0005 :: sample task\n\
             \x20 FOO-0003  :: sample task (blocked)"
        );
        assert_plain(&output);
    }

    #[test]
    fn unfolded_listings_keep_identifiers_in_the_first_column() {
        let output = rows_output(
            vec![
                row(task_list_row::Row::Task(task_row(
                    "FOO-0001",
                    false,
                    Vec::new(),
                ))),
                row(task_list_row::Row::Task(task_row(
                    "FOO-0002",
                    true,
                    Vec::new(),
                ))),
            ],
            false,
        );
        assert_eq!(
            output,
            "FOO-0001  :: sample task\nFOO-0002  :: sample task (blocked)"
        );
    }

    #[test]
    fn trees_indent_members_and_dependents_under_expanded_rows() {
        let output = rows_output(
            vec![
                row(task_list_row::Row::Task(task_row(
                    "FOO-0001",
                    false,
                    vec![task_row("FOO-0002", true, Vec::new())],
                ))),
                row(task_list_row::Row::Group(TaskListGroupRow {
                    path: "release_prep".to_string(),
                    member_count: 2,
                    representative: Some(listed("FOO-0005", false)),
                    members: vec![
                        row(task_list_row::Row::Task(task_row(
                            "FOO-0005",
                            false,
                            Vec::new(),
                        ))),
                        row(task_list_row::Row::Group(TaskListGroupRow {
                            path: "release_prep/docs".to_string(),
                            member_count: 1,
                            representative: Some(listed("FOO-0007", true)),
                            members: vec![row(task_list_row::Row::Task(task_row(
                                "FOO-0007",
                                true,
                                Vec::new(),
                            )))],
                        })),
                    ],
                })),
            ],
            false,
        );
        assert_eq!(
            output,
            "⏷ FOO-0001  :: sample task\n\
             \x20   FOO-0002  :: sample task (blocked)\n\
             ⏷ release_prep (2)\n\
             \x20   FOO-0005  :: sample task\n\
             \x20 ⏷ docs (1)\n\
             \x20     FOO-0007  :: sample task (blocked)"
        );
    }

    #[test]
    fn styled_blocked_lines_are_faint_and_italic_without_a_text_mark() {
        let output =
            render_task_for_filter(&listed("FOO-0003", true), TaskStatusFilter::Active, true);
        let faint = anstyle::Style::new().dimmed().italic();
        let identifier =
            faint.fg_color(Some(anstyle::Color::Rgb(anstyle::RgbColor(100, 149, 237))));
        assert_eq!(
            output,
            format!("{identifier}FOO-0003 {identifier:#}{faint} :: sample task{faint:#}")
        );
    }
    #[test]
    fn rich_diagnostics_keep_lineage_and_report_malformed_relationships() {
        let mut task = sample_task();
        task.blocked_by_statuses = vec![BlockedByStatus {
            id: "AUX-0014".to_string(),
            resolution: BlockedByResolutionKind::Found as i32,
            status: Some(TaskStatus::Done as i32),
            ..Default::default()
        }];
        assert_eq!(
            blocked_by_status_summary(&task.blocked_by_statuses),
            "AUX-0014 (done)"
        );
        assert_eq!(
            blocked_by_status_summary(&[
                BlockedByStatus {
                    id: "AUX-0002".to_string(),
                    resolution: BlockedByResolutionKind::Missing as i32,
                    ..Default::default()
                },
                BlockedByStatus {
                    id: "AUX-0003".to_string(),
                    resolution: BlockedByResolutionKind::Unavailable as i32,
                    reason: Some("store\nclosed".to_string()),
                    ..Default::default()
                },
            ]),
            "AUX-0002 (missing), AUX-0003 (unavailable: store closed)"
        );
        assert_eq!(diagnostics(&task), "");
        task.blocked_by_statuses[0].status = Some(TaskStatus::Active as i32);
        assert!(diagnostics(&task).contains("READY WITH WARNINGS"));
        task.blocked_by_issues.push(pwf_client::pb::BlockedByIssue {
            raw: "bad links".to_string(),
            path: task.file_path.clone(),
            reason: "expected wikilinks".to_string(),
        });
        assert!(diagnostics(&task).contains("Malformed blocked_by metadata"));
    }

    #[test]
    fn launch_diagnostics_apply_only_to_active_tasks() {
        let mut task = sample_task();
        task.launch_issues.push(TaskIssue {
            kind: TaskIssueKind::PlaceholderBody as i32,
        });
        let output = diagnostics(&task);
        assert!(output.contains("Body is a placeholder"));
        assert!(output.contains("Fix: edit FOO-0001.md"));
        task.status = TaskStatus::Done as i32;
        assert_eq!(diagnostics(&task), "");
    }
}
