use clap::Args;
use pwf_client::{pb, project::ProjectClient, task::TaskClient};
use pwf_models::{
    project::ProjectSelector,
    settings::{TaskBodyLinesMax, TaskQueryLimit, UserSettings},
};

use super::{ContentFormat, ContentSelection, render::content};
use crate::console::Console;

#[derive(Args, Debug)]
pub struct Arguments {
    /// Search task text with contiguous word matches and limited typo tolerance.
    #[arg(required = true, num_args = 1.., value_name = "TEXT")]
    text: Vec<String>,
    #[command(flatten)]
    fields: SearchFields,
    /// Search this project; otherwise infer the current directory, then search all projects.
    #[arg(short, long, value_parser = crate::project::parse_project_selector)]
    project: Option<ProjectSelector>,
    /// Cap ranked results. Defaults to `default_query_limit` in config.toml (5).
    #[arg(short = 'n', long, value_name = "N")]
    number: Option<TaskQueryLimit>,
    /// Full content: rich on terminals and md when redirected.
    #[arg(long, num_args = 0..=1, require_equals = true, default_missing_value = "", value_parser = ContentSelection::parse, value_name = "rich|md|json")]
    long: Option<ContentSelection>,
    /// Cap body source lines in interactive rich output; 0 shows the complete body.
    #[arg(long, value_name = "LINES", requires = "long")]
    body_lines: Option<TaskBodyLinesMax>,
}

#[derive(Args, Debug, Default)]
#[group(multiple = false)]
struct SearchFields {
    /// Match only the task title.
    #[arg(long = "on:title")]
    title: bool,
    /// Match only the task body.
    #[arg(long = "on:body")]
    body: bool,
}

impl Arguments {
    pub(super) fn format(&self, console: Console) -> ContentFormat {
        self.long
            .unwrap_or(ContentSelection::Automatic)
            .resolve(console)
    }
}

impl SearchFields {
    const fn field(&self) -> pb::TaskSearchField {
        if self.title {
            pb::TaskSearchField::Title
        } else if self.body {
            pb::TaskSearchField::Body
        } else {
            pb::TaskSearchField::All
        }
    }
}

pub(super) async fn run(
    arguments: &Arguments,
    console: Console,
    settings: &UserSettings,
    client: &TaskClient,
    projects: &ProjectClient,
) -> Result<String, crate::error::Error> {
    let project_id = resolve_project(arguments.project.as_ref(), projects).await?;
    let request = pb::SearchTasksRequest {
        text: arguments.text.join(" "),
        field: arguments.fields.field() as i32,
        project_id,
        status: None,
        detail: pb::ListDetail::Detailed as i32,
        limit: arguments.number.map(|limit| limit.into_inner() as u64),
        claimed: false,
        group: None,
    };
    let results = client.search_tasks(request).await?;
    render_results(results, arguments, console, settings)
}

fn render_results(
    results: pb::SearchTasksResponse,
    arguments: &Arguments,
    console: Console,
    settings: &UserSettings,
) -> Result<String, crate::error::Error> {
    let format = arguments.format(console);
    if format == ContentFormat::Json {
        let tasks: Vec<_> = results
            .found
            .into_iter()
            .map(|found| {
                found
                    .task
                    .ok_or_else(|| anyhow::anyhow!("pwf-server omitted a search result task"))
            })
            .collect::<Result<_, _>>()?;
        return content::json_list(&tasks).map_err(Into::into);
    }
    let mut output = Vec::new();
    let titles_only = console.stdout_terminal() && arguments.long.is_none();
    let body_lines_max = if console.stdout_terminal() {
        arguments
            .body_lines
            .unwrap_or_else(|| settings.task_body_lines_max())
    } else {
        TaskBodyLinesMax::default()
    };
    for pb::FoundTask { task, indices } in results.found {
        let mut task =
            task.ok_or_else(|| anyhow::anyhow!("pwf-server omitted a search result task"))?;
        if format == ContentFormat::Md {
            output.push(task.source.take().ok_or_else(|| {
                anyhow::anyhow!("pwf-server omitted the task file for {}", task.id)
            })?);
            continue;
        }
        if console.color() {
            highlight_task(&mut task, &indices, &arguments.fields);
        }
        if titles_only {
            output.push(super::render::render_task_summary(
                &task.id,
                &task.heading,
                pb::TaskStatus::try_from(task.status).unwrap_or(pb::TaskStatus::Unspecified),
                task.claim.is_some(),
                false,
                settings,
                console.color(),
            ));
            continue;
        }
        output.push(content::rich_projected(
            &content::TaskContent::from(&task).with_body_lines_max(body_lines_max),
            settings,
            console.color(),
            console.stdout_columns(),
        )?);
    }
    Ok(output.join(if titles_only { "\n" } else { "\n\n" }))
}

async fn resolve_project(
    project: Option<&ProjectSelector>,
    projects: &ProjectClient,
) -> Result<Option<String>, crate::error::Error> {
    if let Some(selector) = project {
        let id = crate::project::resolve::resolve_project_id_with_status(
            selector,
            projects,
            pb::ProjectStatusFilter::IncludingPaused,
        )
        .await?;
        return Ok(Some(id.to_string()));
    }
    Ok(
        crate::project::resolve::resolve_project_id_for_working_directory(projects)
            .await?
            .map(|id| id.to_string()),
    )
}

fn highlight_task(task: &mut pb::ListedTask, indices: &[u32], fields: &SearchFields) {
    if fields.title {
        task.heading = highlight(&task.heading, indices, 0);
    } else if fields.body {
        task.body = highlight(&task.body, indices, 0);
    } else {
        let title_start = task.id.chars().count() + 1;
        let body_start = title_start + task.heading.chars().count() + 1;
        task.id = highlight(&task.id, indices, 0);
        task.heading = highlight(&task.heading, indices, title_start);
        task.body = highlight(&task.body, indices, body_start);
    }
}

fn highlight(text: &str, indices: &[u32], offset: usize) -> String {
    let mut output = String::new();
    let mut highlighted = false;
    for (index, character) in text.chars().enumerate() {
        let matched =
            u32::try_from(index + offset).is_ok_and(|index| indices.binary_search(&index).is_ok());
        if matched != highlighted {
            output.push_str(if matched { "\x1b[1;7m" } else { "\x1b[22;27m" });
            highlighted = matched;
        }
        output.push(character);
    }
    if highlighted {
        output.push_str("\x1b[22;27m");
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typo_highlights_use_character_offsets_after_unicode_text() {
        let text = "🙂 café sessoin recovery";
        let indices: Vec<_> = (7..14).collect();
        assert_eq!(
            highlight(text, &indices, 0),
            "🙂 café \x1b[1;7msessoin\x1b[22;27m recovery"
        );
    }
}
