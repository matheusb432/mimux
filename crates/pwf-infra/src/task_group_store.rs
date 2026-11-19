//! SQLite storage of task groups, group membership, and fold choices.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::Context as _;
use pwf_application::ports::task_groups::{
    ProjectGroupingRecords, TaskGroupChange, TaskGroupRecord, TaskGroupStore, TaskGroupStoreError,
    TaskGroupingRecords,
};
use pwf_models::{
    project::ProjectId,
    task::{FoldChoice, TaskGroupName, TaskId},
};
use sqlx::{Sqlite, SqlitePool, Transaction};

/// Shares the process pool; callers serialize writes.
#[derive(Clone)]
pub struct SqliteTaskGroupStore {
    pool: SqlitePool,
    registry_changed: Option<std::sync::Arc<tokio::sync::Notify>>,
}

impl SqliteTaskGroupStore {
    #[must_use]
    pub fn new(pool: SqlitePool) -> Self {
        Self {
            pool,
            registry_changed: None,
        }
    }

    /// Wakes `registry_changed` after each applied change set, so that replication versions it
    /// promptly.
    #[must_use]
    pub fn with_change_notifier(
        mut self,
        registry_changed: std::sync::Arc<tokio::sync::Notify>,
    ) -> Self {
        self.registry_changed = Some(registry_changed);
        self
    }
}

fn store_error(context: &'static str) -> impl FnOnce(anyhow::Error) -> TaskGroupStoreError {
    move |source| TaskGroupStoreError(source.context(context))
}

impl TaskGroupStore for SqliteTaskGroupStore {
    async fn read_task_grouping(
        &self,
        projects: &BTreeSet<ProjectId>,
    ) -> Result<BTreeMap<ProjectId, ProjectGroupingRecords>, TaskGroupStoreError> {
        read_task_grouping(&self.pool, projects)
            .await
            .map_err(store_error("reading task groups"))
    }

    async fn apply_task_group_changes(
        &self,
        project: &ProjectId,
        changes: &[TaskGroupChange],
    ) -> Result<(), TaskGroupStoreError> {
        apply_task_group_changes(&self.pool, project, changes)
            .await
            .map_err(store_error("changing task groups"))?;
        if let Some(registry_changed) = &self.registry_changed {
            registry_changed.notify_one();
        }
        Ok(())
    }

    async fn read_task_grouping_for_task(
        &self,
        task: &TaskId,
    ) -> Result<TaskGroupingRecords, TaskGroupStoreError> {
        read_task_grouping_for_task(&self.pool, task)
            .await
            .map_err(store_error("reading a task's grouping"))
    }
}

async fn read_task_grouping_for_task(
    pool: &SqlitePool,
    task: &TaskId,
) -> anyhow::Result<TaskGroupingRecords> {
    let project_id = task.project_id().as_ref();
    let number = i64::from(task.number());
    let mut transaction = pool.begin().await?;
    let groups = sqlx::query!(
        r#"SELECT task_group.name AS "name!", parent.name AS "parent?"
        FROM tasks_task_groups AS task_group
        LEFT JOIN tasks_task_groups AS parent ON parent.id = task_group.parent_id
        WHERE task_group.project_id = ?
        ORDER BY task_group.name"#,
        project_id,
    )
    .fetch_all(&mut *transaction)
    .await?
    .into_iter()
    .map(|row| {
        anyhow::Ok(TaskGroupRecord {
            name: group_name(&row.name)?,
            parent: row.parent.as_deref().map(group_name).transpose()?,
        })
    })
    .collect::<anyhow::Result<Vec<_>>>()?;
    let task = sqlx::query!(
        r#"SELECT (
            SELECT task_group.name
            FROM tasks_task_group_members AS member
            JOIN tasks_task_groups AS task_group ON task_group.id = member.group_id
            WHERE member.project_id = ? AND member.task_number = ?
        ) AS "group_name?", (
            SELECT followup FROM tasks_task_fold_choices
            WHERE project_id = ? AND task_number = ?
        ) AS "followup?: bool""#,
        project_id,
        number,
        project_id,
        number,
    )
    .fetch_one(&mut *transaction)
    .await?;
    let grouping = TaskGroupingRecords {
        groups,
        group: task.group_name.as_deref().map(group_name).transpose()?,
        fold_choice: task.followup.map(FoldChoice::from_followup),
    };
    transaction.commit().await?;
    Ok(grouping)
}

async fn read_task_grouping(
    pool: &SqlitePool,
    projects: &BTreeSet<ProjectId>,
) -> anyhow::Result<BTreeMap<ProjectId, ProjectGroupingRecords>> {
    let mut grouping: BTreeMap<ProjectId, ProjectGroupingRecords> = projects
        .iter()
        .map(|project| (project.clone(), ProjectGroupingRecords::default()))
        .collect();
    if projects.is_empty() {
        return Ok(grouping);
    }
    let ids = serde_json::to_string(&projects.iter().map(AsRef::as_ref).collect::<Vec<&str>>())?;
    let mut transaction = pool.begin().await?;
    let groups = sqlx::query!(
        r#"SELECT task_group.project_id AS "project_id!", task_group.name AS "name!",
            parent.name AS "parent?"
        FROM tasks_task_groups AS task_group
        LEFT JOIN tasks_task_groups AS parent ON parent.id = task_group.parent_id
        WHERE task_group.project_id IN (SELECT value FROM json_each(?))
        ORDER BY task_group.project_id, task_group.name"#,
        ids,
    )
    .fetch_all(&mut *transaction)
    .await?;
    for row in groups {
        let records = project_records(&mut grouping, &row.project_id)?;
        records.groups.push(TaskGroupRecord {
            name: group_name(&row.name)?,
            parent: row.parent.as_deref().map(group_name).transpose()?,
        });
    }
    let members = sqlx::query!(
        r#"SELECT member.project_id AS "project_id!", member.task_number AS "task_number!",
            task_group.name AS "group_name!"
        FROM tasks_task_group_members AS member
        JOIN tasks_task_groups AS task_group ON task_group.id = member.group_id
        WHERE member.project_id IN (SELECT value FROM json_each(?))
        ORDER BY member.project_id, member.task_number"#,
        ids,
    )
    .fetch_all(&mut *transaction)
    .await?;
    for row in members {
        let task = task_id(&row.project_id, row.task_number)?;
        let records = project_records(&mut grouping, &row.project_id)?;
        records.members.push((task, group_name(&row.group_name)?));
    }
    let fold_choices = sqlx::query!(
        r#"SELECT project_id AS "project_id!", task_number AS "task_number!",
            followup AS "followup!: bool"
        FROM tasks_task_fold_choices
        WHERE project_id IN (SELECT value FROM json_each(?))
        ORDER BY project_id, task_number"#,
        ids,
    )
    .fetch_all(&mut *transaction)
    .await?;
    for row in fold_choices {
        let task = task_id(&row.project_id, row.task_number)?;
        let records = project_records(&mut grouping, &row.project_id)?;
        records
            .fold_choices
            .push((task, FoldChoice::from_followup(row.followup)));
    }
    transaction.commit().await?;
    Ok(grouping)
}

fn project_records<'a>(
    grouping: &'a mut BTreeMap<ProjectId, ProjectGroupingRecords>,
    project_id: &str,
) -> anyhow::Result<&'a mut ProjectGroupingRecords> {
    let project_id = ProjectId::try_new(project_id)
        .with_context(|| format!("stored group project ID {project_id:?} is invalid"))?;
    grouping
        .get_mut(&project_id)
        .with_context(|| format!("read groups of unrequested project {project_id}"))
}

fn group_name(name: &str) -> anyhow::Result<TaskGroupName> {
    TaskGroupName::try_new(name).with_context(|| format!("stored group name {name:?} is invalid"))
}

fn task_id(project_id: &str, number: i64) -> anyhow::Result<TaskId> {
    TaskId::try_new(format!("{project_id}-{number:04}"))
        .with_context(|| format!("stored task number {number} of {project_id} is invalid"))
}

fn task_number(project: &ProjectId, task: &TaskId) -> anyhow::Result<i64> {
    anyhow::ensure!(
        task.project_id() == project,
        "task {task} does not belong to project {project}"
    );
    Ok(i64::from(task.number()))
}

async fn apply_task_group_changes(
    pool: &SqlitePool,
    project: &ProjectId,
    changes: &[TaskGroupChange],
) -> anyhow::Result<()> {
    let mut transaction = pool.begin_with("BEGIN IMMEDIATE").await?;
    for change in changes {
        apply_change(&mut transaction, project, change)
            .await
            .with_context(|| format!("applying {change:?}"))?;
    }
    transaction.commit().await?;
    Ok(())
}

async fn apply_change(
    transaction: &mut Transaction<'_, Sqlite>,
    project: &ProjectId,
    change: &TaskGroupChange,
) -> anyhow::Result<()> {
    let project_id = project.as_ref();
    match change {
        TaskGroupChange::Create { name, parent } => {
            let parent_id = optional_group_id(transaction, project, parent.as_ref()).await?;
            let name = name.as_ref();
            sqlx::query!(
                "INSERT INTO tasks_task_groups (project_id, parent_id, name) VALUES (?, ?, ?)",
                project_id,
                parent_id,
                name,
            )
            .execute(&mut **transaction)
            .await?;
        }
        TaskGroupChange::Rename { name, new_name } => {
            let id = group_id(transaction, project, name).await?;
            let new_name = new_name.as_ref();
            sqlx::query!(
                "UPDATE tasks_task_groups SET name = ? WHERE id = ?",
                new_name,
                id
            )
            .execute(&mut **transaction)
            .await?;
        }
        TaskGroupChange::Reparent { name, parent } => {
            let id = group_id(transaction, project, name).await?;
            let parent_id = optional_group_id(transaction, project, parent.as_ref()).await?;
            sqlx::query!(
                "UPDATE tasks_task_groups SET parent_id = ? WHERE id = ?",
                parent_id,
                id
            )
            .execute(&mut **transaction)
            .await?;
        }
        TaskGroupChange::Remove { name } => {
            let id = group_id(transaction, project, name).await?;
            sqlx::query!(
                "UPDATE tasks_task_groups
                SET parent_id = (SELECT parent_id FROM tasks_task_groups WHERE id = ?)
                WHERE parent_id = ?",
                id,
                id,
            )
            .execute(&mut **transaction)
            .await?;
            sqlx::query!("DELETE FROM tasks_task_groups WHERE id = ?", id)
                .execute(&mut **transaction)
                .await?;
        }
        TaskGroupChange::Assign { task, group } => {
            assign_task(transaction, project, task, group.as_ref()).await?;
        }
        TaskGroupChange::ChooseFold { task, choice } => {
            choose_fold(transaction, project, task, *choice).await?;
        }
    }
    Ok(())
}

async fn assign_task(
    transaction: &mut Transaction<'_, Sqlite>,
    project: &ProjectId,
    task: &TaskId,
    group: Option<&TaskGroupName>,
) -> anyhow::Result<()> {
    let project_id = project.as_ref();
    let number = task_number(project, task)?;
    let Some(group) = group else {
        sqlx::query!(
            "DELETE FROM tasks_task_group_members WHERE project_id = ? AND task_number = ?",
            project_id,
            number,
        )
        .execute(&mut **transaction)
        .await?;
        return Ok(());
    };
    let group_id = group_id(transaction, project, group).await?;
    sqlx::query!(
        "INSERT INTO tasks_task_group_members (project_id, task_number, group_id)
        VALUES (?, ?, ?)
        ON CONFLICT (project_id, task_number)
        DO UPDATE SET group_id = excluded.group_id",
        project_id,
        number,
        group_id,
    )
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

async fn choose_fold(
    transaction: &mut Transaction<'_, Sqlite>,
    project: &ProjectId,
    task: &TaskId,
    choice: Option<FoldChoice>,
) -> anyhow::Result<()> {
    let project_id = project.as_ref();
    let number = task_number(project, task)?;
    let Some(choice) = choice else {
        sqlx::query!(
            "DELETE FROM tasks_task_fold_choices WHERE project_id = ? AND task_number = ?",
            project_id,
            number,
        )
        .execute(&mut **transaction)
        .await?;
        return Ok(());
    };
    let followup = choice.is_followup();
    sqlx::query!(
        "INSERT INTO tasks_task_fold_choices (project_id, task_number, followup)
        VALUES (?, ?, ?)
        ON CONFLICT (project_id, task_number)
        DO UPDATE SET followup = excluded.followup",
        project_id,
        number,
        followup,
    )
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

async fn optional_group_id(
    transaction: &mut Transaction<'_, Sqlite>,
    project: &ProjectId,
    name: Option<&TaskGroupName>,
) -> anyhow::Result<Option<i64>> {
    match name {
        Some(name) => group_id(transaction, project, name).await.map(Some),
        None => Ok(None),
    }
}

async fn group_id(
    transaction: &mut Transaction<'_, Sqlite>,
    project: &ProjectId,
    name: &TaskGroupName,
) -> anyhow::Result<i64> {
    let project_id = project.as_ref();
    let name_value = name.as_ref();
    sqlx::query_scalar!(
        r#"SELECT id AS "id!" FROM tasks_task_groups WHERE project_id = ? AND name = ?"#,
        project_id,
        name_value,
    )
    .fetch_optional(&mut **transaction)
    .await?
    .with_context(|| format!("group {name} does not exist in project {project}"))
}

#[cfg(test)]
mod tests;
