//! Lists, edits, and removes a project's task groups.

use clap::{ArgGroup, Args, Subcommand};
use pwf_client::{
    pb::{self, ClearField, ProjectStatusFilter, string_patch_field},
    project::ProjectClient,
    task::TaskClient,
};
use pwf_models::{
    project::{ProjectId, ProjectSelector},
    task::TaskGroupName,
};

use crate::{
    confirmation::{ConfirmationAnswer, ConfirmationMode, prompt_error},
    console::Console,
    render::{ConfirmationDefault, ConfirmationDialog, ConfirmationTone, Field},
};

#[derive(Args, Debug)]
pub struct Arguments {
    #[command(subcommand)]
    pub(crate) command: Command,
}

#[derive(Subcommand, Debug)]
pub enum Command {
    /// List a project's groups as a tree with each group's active and backlogged task count.
    #[command(visible_alias = "ls")]
    List(ListArguments),
    /// Rename a group or move it under another group.
    Edit(EditArguments),
    /// Remove a group; its tasks become ungrouped and its subgroups move to its parent.
    #[command(visible_alias = "remove")]
    Rm(RemoveArguments),
}

#[derive(Args, Debug)]
pub struct ListArguments {
    /// Managed project ID or name [default: the registered project containing the current
    /// directory].
    #[arg(value_name = "PROJECT", value_parser = crate::project::parse_project_selector)]
    project: Option<ProjectSelector>,
}

#[derive(Args, Debug)]
#[command(group(ArgGroup::new("group_edit").required(true).multiple(true)))]
pub struct EditArguments {
    /// Managed project ID or name.
    #[arg(value_name = "PROJECT", value_parser = crate::project::parse_project_selector)]
    project: ProjectSelector,
    /// Group name; names are unique within a project.
    #[arg(value_name = "NAME")]
    name: TaskGroupName,
    /// New group name.
    #[arg(long = "name", value_name = "NEW", group = "group_edit")]
    new_name: Option<TaskGroupName>,
    /// Move the group under this group.
    #[arg(
        long,
        value_name = "PARENT",
        group = "group_edit",
        conflicts_with = "no_parent"
    )]
    parent: Option<TaskGroupName>,
    /// Make the group a top-level group.
    #[arg(long, group = "group_edit")]
    no_parent: bool,
}

#[derive(Args, Debug)]
pub struct RemoveArguments {
    /// Managed project ID or name.
    #[arg(value_name = "PROJECT", value_parser = crate::project::parse_project_selector)]
    project: ProjectSelector,
    /// Group name.
    #[arg(value_name = "NAME")]
    name: TaskGroupName,
    /// Skip the removal confirmation (assume yes).
    #[arg(long = "yes", short = 'y')]
    assume_yes: bool,
}

pub async fn run(
    arguments: &Arguments,
    console: Console,
    tasks: &TaskClient,
    projects: &ProjectClient,
) -> Result<String, crate::error::Error> {
    match &arguments.command {
        Command::List(arguments) => list(arguments, tasks, projects).await,
        Command::Edit(arguments) => edit(arguments, tasks, projects).await,
        Command::Rm(arguments) => remove(arguments, console, tasks, projects).await,
    }
}

async fn list(
    arguments: &ListArguments,
    tasks: &TaskClient,
    projects: &ProjectClient,
) -> Result<String, crate::error::Error> {
    let project_id = match &arguments.project {
        Some(project) => resolve(project, projects).await?,
        None => working_directory_project(projects).await?,
    };
    let groups = tasks
        .list_task_groups(pb::ListTaskGroupsRequest {
            project_id: project_id.to_string(),
        })
        .await?
        .groups;
    Ok(render_tree(&project_id, &groups))
}

async fn edit(
    arguments: &EditArguments,
    tasks: &TaskClient,
    projects: &ProjectClient,
) -> Result<String, crate::error::Error> {
    let project_id = resolve(&arguments.project, projects).await?;
    let parent = match (&arguments.parent, arguments.no_parent) {
        (Some(parent), _) => Some(string_patch_field::Operation::Set(parent.to_string())),
        (None, true) => Some(string_patch_field::Operation::Clear(ClearField {})),
        (None, false) => None,
    };
    tasks
        .update_task_group(pb::UpdateTaskGroupRequest {
            project_id: project_id.to_string(),
            name: arguments.name.to_string(),
            new_name: arguments.new_name.as_ref().map(ToString::to_string),
            parent: parent.map(|operation| pb::StringPatchField {
                operation: Some(operation),
            }),
        })
        .await?;
    let name = arguments.new_name.as_ref().unwrap_or(&arguments.name);
    Ok(format!("Edited group: {name}"))
}

async fn remove(
    arguments: &RemoveArguments,
    console: Console,
    tasks: &TaskClient,
    projects: &ProjectClient,
) -> Result<String, crate::error::Error> {
    let mode = console.confirmation_mode(arguments.assume_yes)?;
    let project_id = resolve(&arguments.project, projects).await?;
    if mode == ConfirmationMode::Prompt {
        let groups = tasks
            .list_task_groups(pb::ListTaskGroupsRequest {
                project_id: project_id.to_string(),
            })
            .await?
            .groups;
        let group = groups
            .iter()
            .find(|group| leaf(&group.path) == arguments.name.as_ref());
        let dialog = removal_dialog(&project_id, &arguments.name, group);
        let answer = console
            .confirm(&dialog)
            .map_err(|error| prompt_error("group removal", error))?;
        if answer == ConfirmationAnswer::Declined {
            return Ok(format!(
                "# remove group {}: aborted\nnothing removed.",
                arguments.name
            ));
        }
    }
    tasks
        .delete_task_group(pb::DeleteTaskGroupRequest {
            project_id: project_id.to_string(),
            name: arguments.name.to_string(),
        })
        .await?;
    Ok(format!("Removed group: {}", arguments.name))
}

fn removal_dialog(
    project_id: &ProjectId,
    name: &TaskGroupName,
    group: Option<&pb::TaskGroup>,
) -> ConfirmationDialog {
    let mut details = vec![
        Field::new(
            "Group",
            group.map_or_else(|| name.to_string(), |group| group.path.clone()),
        ),
        Field::new("Project", project_id),
    ];
    if let Some(group) = group {
        details.push(Field::new("Open tasks", group.open_member_count));
    }
    details.push(Field::new(
        "Effect",
        "its tasks become ungrouped and its subgroups move to its parent",
    ));
    ConfirmationDialog::new(
        "Confirm group removal",
        details,
        "Remove this group?",
        ConfirmationDefault::No,
        ConfirmationTone::Destructive,
    )
}

async fn resolve(
    project: &ProjectSelector,
    projects: &ProjectClient,
) -> Result<ProjectId, crate::error::Error> {
    crate::project::resolve::resolve_project_id_with_status(
        project,
        projects,
        ProjectStatusFilter::IncludingPaused,
    )
    .await
}

async fn working_directory_project(
    projects: &ProjectClient,
) -> Result<ProjectId, crate::error::Error> {
    crate::project::resolve::resolve_project_id_for_working_directory(projects)
        .await?
        .ok_or_else(|| {
            anyhow::anyhow!(
                "pass a project ID or name; the current directory is in no registered project"
            )
            .into()
        })
}

fn leaf(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// One group per line in tree order, indented under its parent, with its open-task count.
fn render_tree(project_id: &ProjectId, groups: &[pb::TaskGroup]) -> String {
    if groups.is_empty() {
        return format!("No groups in {project_id}.");
    }
    groups
        .iter()
        .map(|group| {
            let depth = group.path.matches('/').count();
            format!(
                "{}{} ({})",
                "  ".repeat(depth),
                leaf(&group.path),
                group.open_member_count
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn group_trees_indent_children_under_their_parents() {
        let group = |path: &str, open_member_count| pb::TaskGroup {
            path: path.to_string(),
            open_member_count,
        };
        let project = ProjectId::try_new("FOO").unwrap();
        assert_eq!(
            render_tree(
                &project,
                &[
                    group("release_prep", 1),
                    group("release_prep/docs", 2),
                    group("release_prep/docs/api", 0),
                    group("backend", 3),
                ]
            ),
            "release_prep (1)\n  docs (2)\n    api (0)\nbackend (3)"
        );
        assert_eq!(render_tree(&project, &[]), "No groups in FOO.");
    }
}
