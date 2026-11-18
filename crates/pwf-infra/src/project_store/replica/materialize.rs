//! Applies a merge plan's project rows, groupings, and allocation counters to the registry.

use pwf_application::{
    ports::task_groups::ProjectGroupingRecords,
    replication::merge::{MergePlan, PlannedProject},
};
use pwf_models::project::ProjectId;
use sqlx::{Sqlite, Transaction};

use super::super::source_record;

pub(super) async fn apply(
    transaction: &mut Transaction<'_, Sqlite>,
    plan: &MergePlan,
) -> anyhow::Result<()> {
    for id in plan
        .projects
        .iter()
        .filter_map(|(id, project)| project.is_none().then_some(id))
    {
        let id = id.as_ref();
        // Groups, members, and fold choices cascade with the project row.
        sqlx::query!("DELETE FROM projects WHERE id = ?", id)
            .execute(&mut **transaction)
            .await?;
    }
    let written: Vec<(&ProjectId, &PlannedProject)> = plan
        .projects
        .iter()
        .filter_map(|(id, project)| project.as_ref().map(|project| (id, project)))
        .collect();
    // Titles and task paths are unique, so moving them between projects in one merge needs
    // every rewritten row out of the way first.
    for (id, _) in &written {
        let placeholder = format!("\u{1}replica:{id}");
        let id = id.as_ref();
        sqlx::query!(
            "UPDATE projects SET title = ?, tasks_path = ? WHERE id = ?",
            placeholder,
            placeholder,
            id,
        )
        .execute(&mut **transaction)
        .await?;
    }
    for (id, project) in written {
        write_project(transaction, id, project).await?;
    }
    for (project, grouping) in &plan.groupings {
        write_grouping(transaction, project, grouping).await?;
    }
    for (project, number) in &plan.task_sequences {
        let project = project.as_ref();
        let number = i64::from(*number);
        sqlx::query!(
            "UPDATE projects SET last_task_number = MAX(COALESCE(last_task_number, 0), ?) WHERE id = ?",
            number,
            project,
        )
        .execute(&mut **transaction)
        .await?;
    }
    Ok(())
}

async fn write_project(
    transaction: &mut Transaction<'_, Sqlite>,
    id: &ProjectId,
    planned: &PlannedProject,
) -> anyhow::Result<()> {
    let project = &planned.fields;
    let source_id = match &project.source {
        Some(source) => Some(source_record::get_or_insert(transaction, source).await?),
        None => None,
    };
    let id = id.as_ref();
    let title = project.title.as_ref();
    let tasks_kind = project.tasks.kind().to_string();
    let tasks_path = project.tasks.path().as_ref();
    let obsidian_vault = project.obsidian_vault.as_ref().map(AsRef::<str>::as_ref);
    let created_at = project.created_at.as_ref();
    let (landing_mode, landing_command) = super::super::landing_columns(&planned.landing);
    sqlx::query!(
        r#"INSERT INTO projects (
            id, project_source_id, title, tasks_kind, tasks_path, obsidian_vault,
            snapshot_enabled, landing_mode, landing_command, created_at, paused_at
        )
        VALUES (
            ?, ?, ?, ?, ?, ?, ?, ?, ?, ?,
            CASE WHEN ? THEN strftime('%Y-%m-%dT%H:%M:%fZ', 'now') END
        )
        ON CONFLICT (id) DO UPDATE SET
            project_source_id = excluded.project_source_id,
            title = excluded.title,
            tasks_kind = excluded.tasks_kind,
            tasks_path = excluded.tasks_path,
            obsidian_vault = excluded.obsidian_vault,
            snapshot_enabled = excluded.snapshot_enabled,
            landing_mode = excluded.landing_mode,
            landing_command = excluded.landing_command,
            created_at = excluded.created_at,
            paused_at = CASE
                WHEN excluded.paused_at IS NULL THEN NULL
                ELSE COALESCE(projects.paused_at, excluded.paused_at)
            END"#,
        id,
        source_id,
        title,
        tasks_kind,
        tasks_path,
        obsidian_vault,
        planned.snapshot_enabled,
        landing_mode,
        landing_command,
        created_at,
        planned.paused,
    )
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

/// Replaces the project's groups, members, and fold choices. Group row IDs are local, so the
/// rewrite assigns new ones.
async fn write_grouping(
    transaction: &mut Transaction<'_, Sqlite>,
    project: &ProjectId,
    grouping: &ProjectGroupingRecords,
) -> anyhow::Result<()> {
    let project_id = project.as_ref();
    sqlx::query!(
        "DELETE FROM task_group_members WHERE project_id = ?",
        project_id
    )
    .execute(&mut **transaction)
    .await?;
    sqlx::query!(
        "DELETE FROM task_fold_choices WHERE project_id = ?",
        project_id
    )
    .execute(&mut **transaction)
    .await?;
    sqlx::query!("DELETE FROM task_groups WHERE project_id = ?", project_id)
        .execute(&mut **transaction)
        .await?;
    for group in &grouping.groups {
        let name = group.name.as_ref();
        sqlx::query!(
            "INSERT INTO task_groups (project_id, name) VALUES (?, ?)",
            project_id,
            name,
        )
        .execute(&mut **transaction)
        .await?;
    }
    for group in &grouping.groups {
        let Some(parent) = &group.parent else {
            continue;
        };
        let name = group.name.as_ref();
        let parent = parent.as_ref();
        sqlx::query!(
            "UPDATE task_groups SET parent_id = (
                SELECT parent.id FROM task_groups AS parent
                WHERE parent.project_id = ? AND parent.name = ?
            )
            WHERE project_id = ? AND name = ?",
            project_id,
            parent,
            project_id,
            name,
        )
        .execute(&mut **transaction)
        .await?;
    }
    for (task, group) in &grouping.members {
        let number = i64::from(task.number());
        let group = group.as_ref();
        sqlx::query!(
            "INSERT INTO task_group_members (project_id, task_number, group_id)
            SELECT ?, ?, id FROM task_groups WHERE project_id = ? AND name = ?",
            project_id,
            number,
            project_id,
            group,
        )
        .execute(&mut **transaction)
        .await?;
    }
    for (task, choice) in &grouping.fold_choices {
        let number = i64::from(task.number());
        let followup = choice.is_followup();
        sqlx::query!(
            "INSERT INTO task_fold_choices (project_id, task_number, followup) VALUES (?, ?, ?)",
            project_id,
            number,
            followup,
        )
        .execute(&mut **transaction)
        .await?;
    }
    Ok(())
}
