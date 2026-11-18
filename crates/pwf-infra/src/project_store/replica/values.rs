//! Reads the registry tables as replicated values, with paths below the home directory in the
//! `~/` form.

use std::collections::BTreeMap;

use anyhow::Context as _;
use pwf_application::replication::home_relative_path;
use pwf_models::{
    project::{
        HomeDirectory, ObsidianVault, Project, ProjectId, ProjectSource, ProjectSourceValue,
        ProjectTasks, ProjectTasksPath,
    },
    task::{FoldChoice, TaskGroupName, TaskId},
};
use pwf_wire::replication::{ProjectReplica, ReplicaValues, TaskGroupKey, TaskGroupReplica};
use sqlx::{Sqlite, Transaction};

pub(super) async fn read(
    transaction: &mut Transaction<'_, Sqlite>,
    home: &HomeDirectory,
) -> anyhow::Result<ReplicaValues> {
    let mut values = ReplicaValues::default();
    for row in project_query!("ORDER BY projects.id")
        .fetch_all(&mut **transaction)
        .await?
    {
        let project = super::super::project_from_row(row)?;
        values
            .project_pauses
            .insert(project.id.clone(), project.is_paused);
        values
            .project_snapshots
            .insert(project.id.clone(), project.snapshot_enabled);
        if project.landing.is_on() {
            values
                .project_landings
                .insert(project.id.clone(), project.landing.clone());
        }
        values
            .projects
            .insert(project.id.clone(), project_replica(project, home)?);
    }
    let groups = sqlx::query!(
        r#"SELECT task_group.project_id AS "project_id!", task_group.name AS "name!",
            parent.name AS "parent?"
        FROM task_groups AS task_group
        LEFT JOIN task_groups AS parent ON parent.id = task_group.parent_id"#
    )
    .fetch_all(&mut **transaction)
    .await?;
    for row in groups {
        values.task_groups.insert(
            TaskGroupKey {
                project: project_id(&row.project_id)?,
                name: group_name(&row.name)?,
            },
            TaskGroupReplica {
                parent: row.parent.as_deref().map(group_name).transpose()?,
            },
        );
    }
    let members = sqlx::query!(
        r#"SELECT member.project_id AS "project_id!", member.task_number AS "task_number!",
            task_group.name AS "group_name!"
        FROM task_group_members AS member
        JOIN task_groups AS task_group ON task_group.id = member.group_id"#
    )
    .fetch_all(&mut **transaction)
    .await?;
    for row in members {
        values.task_group_members.insert(
            task_id(&row.project_id, row.task_number)?,
            group_name(&row.group_name)?,
        );
    }
    let fold_choices = sqlx::query!(
        r#"SELECT project_id AS "project_id!", task_number AS "task_number!",
            followup AS "followup!: bool"
        FROM task_fold_choices"#
    )
    .fetch_all(&mut **transaction)
    .await?;
    for row in fold_choices {
        values.task_fold_choices.insert(
            task_id(&row.project_id, row.task_number)?,
            FoldChoice::from_followup(row.followup),
        );
    }
    Ok(values)
}

/// Reads each initialized task-ID allocation counter.
pub(super) async fn read_task_sequences(
    transaction: &mut Transaction<'_, Sqlite>,
) -> anyhow::Result<BTreeMap<ProjectId, u16>> {
    sqlx::query!(
        r#"SELECT id AS "id!", last_task_number AS "last_task_number!"
        FROM projects WHERE last_task_number IS NOT NULL"#
    )
    .fetch_all(&mut **transaction)
    .await?
    .into_iter()
    .map(|row| Ok((project_id(&row.id)?, u16::try_from(row.last_task_number)?)))
    .collect()
}

fn project_replica(project: Project, home: &HomeDirectory) -> anyhow::Result<ProjectReplica> {
    let relative = |path: &str| home_relative_path(path, home);
    Ok(ProjectReplica {
        source: project
            .source
            .map(|source| {
                ProjectSourceValue::try_new(relative(source.value().as_ref()))
                    .map(|value| ProjectSource::new(source.kind(), value))
            })
            .transpose()?,
        tasks: ProjectTasks::new(
            project.tasks.kind(),
            ProjectTasksPath::try_new(relative(project.tasks.path().as_ref()))?,
        ),
        obsidian_vault: project
            .obsidian_vault
            .map(|vault| ObsidianVault::try_new(relative(vault.as_ref())))
            .transpose()?,
        title: project.title,
        created_at: project.created_at,
    })
}

pub(super) fn project_id(raw: &str) -> anyhow::Result<ProjectId> {
    ProjectId::try_new(raw).with_context(|| format!("stored project ID {raw:?} is invalid"))
}

pub(super) fn group_name(raw: &str) -> anyhow::Result<TaskGroupName> {
    TaskGroupName::try_new(raw).with_context(|| format!("stored group name {raw:?} is invalid"))
}

fn task_id(project_id: &str, number: i64) -> anyhow::Result<TaskId> {
    TaskId::try_new(format!("{project_id}-{number:04}"))
        .with_context(|| format!("stored task number {number} of {project_id} is invalid"))
}
