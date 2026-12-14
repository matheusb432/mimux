use std::fmt::Write as _;

use pwf_client::{PwfClient, pb};
use schemars::JsonSchema;
use serde::Deserialize;

use crate::{
    ToolError, project,
    vocabulary::{self, StatusFilter},
};

const LIMIT_DEFAULT: u32 = 20;
const LIMIT_MAX: u32 = 200;

#[derive(Debug, Deserialize, JsonSchema)]
pub(crate) struct Parameters {
    /// Words that must each appear in the ID, title, or body; one typo is tolerated per long word.
    query: Option<String>,
    /// Project ID or name. Default: the project containing the working directory, else every
    /// project.
    project: Option<String>,
    /// Default: active, or all when query is set.
    status: Option<StatusFilter>,
    /// Maximum tasks returned. Default 20, at most 200.
    limit: Option<u32>,
    /// Only tasks an agent is executing now.
    running: Option<bool>,
    /// Group subtree by name or path; needs a project. Lists expand; searches stay flat.
    group: Option<String>,
    /// One line per task instead of folding groups and blocked tasks.
    flat: Option<bool>,
}

pub(crate) async fn execute(
    client: &PwfClient,
    directory: Option<&std::path::Path>,
    parameters: Parameters,
) -> Result<String, ToolError> {
    let limit = parameters
        .limit
        .unwrap_or(LIMIT_DEFAULT)
        .clamp(1, LIMIT_MAX);
    let project_id = project::resolve(client, parameters.project.as_deref(), directory).await?;
    let mut output = String::new();
    if parameters.project.is_none()
        && let Some(project_id) = &project_id
    {
        let _ = writeln!(output, "scope: {project_id} (working directory)");
    }
    if parameters.group.is_some() && project_id.is_none() {
        return Err(ToolError::InvalidInput(
            "group requires a project outside a registered project directory".to_string(),
        ));
    }
    let selection = pb::ListTasksRequest {
        project_id: project_id.map(|id| id.to_string()),
        include_paused_projects: true,
        claimed: parameters.running.unwrap_or(false),
        folding: if parameters.flat.unwrap_or(false) {
            pb::TaskListFolding::Flat
        } else {
            pb::TaskListFolding::Folded
        } as i32,
        group: parameters.group,
        ..Default::default()
    };
    let found = find(
        client,
        parameters.query.as_deref(),
        parameters.status,
        selection,
        limit,
        &mut output,
    )
    .await?;
    if found == 0 {
        output.push_str("no matching tasks\n");
    }
    Ok(output)
}

/// Lists the selection, or ranks its text matches when a query is supplied.
async fn find(
    client: &PwfClient,
    query: Option<&str>,
    status: Option<StatusFilter>,
    selection: pb::ListTasksRequest,
    limit: u32,
    output: &mut String,
) -> Result<usize, ToolError> {
    if let Some(query) = query {
        let request = pb::ListTasksRequest {
            status: Some(status.unwrap_or(StatusFilter::All).wire() as i32),
            detail: pb::ListDetail::Preview as i32,
            ..selection
        };
        return search(client, query, request, limit, output).await;
    }
    let request = pb::ListTasksRequest {
        number: Some(u64::from(limit)),
        status: Some(status.unwrap_or(StatusFilter::Active).wire() as i32),
        detail: pb::ListDetail::Summary as i32,
        page_size: limit,
        ..selection
    };
    list(client, request, output).await
}

async fn list(
    client: &PwfClient,
    request: pb::ListTasksRequest,
    output: &mut String,
) -> Result<usize, ToolError> {
    let page = client.task().list_tasks(request).await?;
    for task in &page.tasks {
        render_task(task, true, output);
    }
    for row in &page.rows {
        render_row(row, 0, output);
    }
    if page.hidden > 0 {
        let _ = writeln!(output, "{} more not shown", page.hidden);
    }
    Ok(page.tasks.len() + page.rows.len())
}

/// Folded rows take one line; expanded groups and blockers indent their members below them.
fn render_row(row: &pb::TaskListRow, depth: usize, output: &mut String) {
    match &row.row {
        Some(pb::task_list_row::Row::Task(row)) => render_task_row(row, depth, output),
        Some(pb::task_list_row::Row::Group(group)) => {
            output.push_str(&INDENT.repeat(depth));
            if group.members.is_empty() {
                let _ = write!(output, "▸ {} ({}) next ", group.path, group.member_count);
                if let Some(representative) = &group.representative {
                    render_task(representative, false, output);
                } else {
                    output.push('\n');
                }
                return;
            }
            let _ = writeln!(output, "▾ {} ({})", group.path, group.member_count);
            for member in &group.members {
                render_row(member, depth + 1, output);
            }
        }
        None => {}
    }
}

const INDENT: &str = "  ";

fn render_task_row(row: &pb::TaskListTaskRow, depth: usize, output: &mut String) {
    let Some(task) = &row.task else {
        return;
    };
    output.push_str(&INDENT.repeat(depth));
    render_task(task, false, output);
    if row.dependent_count > 0 && row.dependents.is_empty() {
        output.pop();
        let _ = writeln!(output, " (+{} blocked)", row.dependent_count);
    }
    for dependent in &row.dependents {
        render_task_row(dependent, depth + 1, output);
    }
}

async fn search(
    client: &PwfClient,
    query: &str,
    selection: pb::ListTasksRequest,
    limit: u32,
    output: &mut String,
) -> Result<usize, ToolError> {
    let results = client
        .task()
        .search_tasks(pb::SearchTasksRequest {
            text: query.to_string(),
            field: pb::TaskSearchField::All as i32,
            project_id: selection.project_id,
            status: selection.status,
            limit: Some(u64::from(limit)),
            detail: pb::ListDetail::Summary as i32,
            claimed: selection.claimed,
            group: selection.group,
        })
        .await?;
    for found in &results.found {
        render_task(
            found
                .task
                .as_ref()
                .ok_or(ToolError::UnexpectedResponse("search result task missing"))?,
            true,
            output,
        );
    }
    if results.hidden > 0 {
        let _ = writeln!(output, "{} more not shown", results.hidden);
    }
    Ok(results.found.len())
}

/// One task line; `with_group` names the task's group where no group row encloses it.
fn render_task(task: &pb::ListedTask, with_group: bool, output: &mut String) {
    let _ = write!(
        output,
        "{} [{}",
        task.id,
        vocabulary::status_label(task.status)
    );
    if let Some(priority) = task.priority.and_then(vocabulary::priority_label) {
        let _ = write!(output, ", {priority}");
    }
    let _ = write!(output, "] {}", task.heading);
    if task.blocked {
        output.push_str(" (blocked)");
    }
    if let Some(group) = task.group.as_deref().filter(|_| with_group) {
        let _ = write!(output, " (group: {group})");
    }
    if let Some(claim) = &task.claim {
        let _ = write!(output, " (running: {})", vocabulary::claim_label(claim));
    }
    output.push('\n');
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_status_and_priority_before_the_title() {
        let mut output = String::new();
        render_task(
            &pb::ListedTask {
                id: "PWF-0001".to_string(),
                status: pb::TaskStatus::Backlog as i32,
                priority: Some(pb::PriorityTier::High as i32),
                heading: "Ship it".to_string(),
                ..Default::default()
            },
            true,
            &mut output,
        );
        assert_eq!(output, "PWF-0001 [backlog, high] Ship it\n");
    }

    fn listed(id: &str, blocked: bool) -> pb::ListedTask {
        pb::ListedTask {
            id: id.to_string(),
            status: pb::TaskStatus::Active as i32,
            heading: "Ship it".to_string(),
            blocked,
            ..Default::default()
        }
    }

    fn task_row(id: &str, blocked: bool, dependents: Vec<pb::TaskListTaskRow>) -> pb::TaskListRow {
        pb::TaskListRow {
            row: Some(pb::task_list_row::Row::Task(pb::TaskListTaskRow {
                task: Some(listed(id, blocked)),
                dependent_count: dependents.len() as u64,
                dependents,
            })),
        }
    }

    #[test]
    fn folded_rows_name_their_representative_and_mark_blocked_tasks() {
        let mut output = String::new();
        let rows = [
            pb::TaskListRow {
                row: Some(pb::task_list_row::Row::Task(pb::TaskListTaskRow {
                    task: Some(listed("FOO-0001", false)),
                    dependent_count: 2,
                    dependents: Vec::new(),
                })),
            },
            pb::TaskListRow {
                row: Some(pb::task_list_row::Row::Group(pb::TaskListGroupRow {
                    path: "release_prep".to_string(),
                    member_count: 3,
                    representative: Some(listed("FOO-0012", false)),
                    members: Vec::new(),
                })),
            },
            task_row("FOO-0004", true, Vec::new()),
        ];
        for row in &rows {
            render_row(row, 0, &mut output);
        }
        assert_eq!(
            output,
            "FOO-0001 [active] Ship it (+2 blocked)\n\
             ▸ release_prep (3) next FOO-0012 [active] Ship it\n\
             FOO-0004 [active] Ship it (blocked)\n"
        );
    }

    #[test]
    fn expanded_groups_indent_members_and_dependents() {
        let mut output = String::new();
        let blocked = match task_row("FOO-0002", true, Vec::new()).row {
            Some(pb::task_list_row::Row::Task(row)) => vec![row],
            _ => Vec::new(),
        };
        render_row(
            &pb::TaskListRow {
                row: Some(pb::task_list_row::Row::Group(pb::TaskListGroupRow {
                    path: "release_prep/docs".to_string(),
                    member_count: 2,
                    representative: Some(listed("FOO-0001", false)),
                    members: vec![task_row("FOO-0001", false, blocked)],
                })),
            },
            0,
            &mut output,
        );
        assert_eq!(
            output,
            "▾ release_prep/docs (2)\n\
             \x20 FOO-0001 [active] Ship it\n\
             \x20   FOO-0002 [active] Ship it (blocked)\n"
        );
    }
}
