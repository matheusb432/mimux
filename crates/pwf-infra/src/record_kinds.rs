//! The tasks module's record kinds, which it registers with the replica layer: each kind reads its
//! value from the tasks tables and applies a peer's value or tombstone inside the layer's
//! transaction. The capture triggers in the tasks catalog version every local write.
//!
//! Concurrent edits on two boxes can leave a group whose parent is gone, cyclic, or too deep, or a
//! member of a removed group; applying repairs them the same way on every box, as new writes of
//! the applying box. A peer's project whose title or task directory another project here holds
//! parks until the user renames one of them.

use std::{
    collections::{BTreeMap, HashSet},
    path::{Component, Path},
};

use anyhow::Context as _;
use mimux_replica_application::ports::{
    ModuleJoinMatch, RecordKeyRename, RecordKindReads, RecordKindWrites, RecordKinds,
    ReplicaConnection,
};
use mimux_replica_models::{
    EncodedRecordValue, RecordEnvelope, RecordKey, RecordKindMerge, RecordKindName, RecordKindSpec,
    RecordName, ReplicaApplyRefusal, ReplicaVersion,
};
use pwf_application::task::group::repair_group_tree::repair_group_tree;
use pwf_models::{
    project::{
        HomeDirectory, ObsidianVault, ProjectCreatedAt, ProjectId, ProjectLandingCommand,
        ProjectName, ProjectSourceKind, ProjectSourceValue, ProjectTasksKind, ProjectTasksPath,
    },
    task::{TaskGroupName, TaskId},
};
use pwf_wire::replica::{
    ProjectLandingRecordValue, ProjectRecordValue, ProjectSourceRecordValue,
    TaskFoldChoiceRecordValue, TaskGroupMemberRecordValue, TaskGroupRecordValue,
    decode_record_value, encode_record_value,
};
use sqlx::{Row as _, SqliteConnection};

/// The tasks module's kinds, in the order a page applies them: a record references only kinds
/// before it.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum TasksRecordKind {
    Project,
    ProjectPause,
    ProjectSnapshot,
    ProjectLanding,
    TaskNumber,
    TaskGroup,
    TaskGroupMember,
    TaskFoldChoice,
}

impl TasksRecordKind {
    pub const ALL: [Self; 8] = [
        Self::Project,
        Self::ProjectPause,
        Self::ProjectSnapshot,
        Self::ProjectLanding,
        Self::TaskNumber,
        Self::TaskGroup,
        Self::TaskGroupMember,
        Self::TaskFoldChoice,
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Project => "tasks.project",
            Self::ProjectPause => "tasks.project_pause",
            Self::ProjectSnapshot => "tasks.project_snapshot",
            Self::ProjectLanding => "tasks.project_landing",
            Self::TaskNumber => "tasks.task_number",
            Self::TaskGroup => "tasks.task_group",
            Self::TaskGroupMember => "tasks.task_group_member",
            Self::TaskFoldChoice => "tasks.task_fold_choice",
        }
    }

    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.as_str() == name)
    }
}

/// What applying a tasks record changed, which the module's caches follow.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TasksApplied {
    pub kind: TasksRecordKind,
}

/// The tasks module's kinds, resolving \`~/\` paths against this box's home.
pub struct TasksRecordKinds {
    specs: Vec<RecordKindSpec>,
    home: HomeDirectory,
}

impl TasksRecordKinds {
    pub fn new(home: HomeDirectory) -> anyhow::Result<Self> {
        let specs = TasksRecordKind::ALL
            .into_iter()
            .map(|kind| {
                Ok(RecordKindSpec {
                    name: RecordKindName::try_new(kind.as_str().to_owned())
                        .with_context(|| format!("naming the {kind:?} kind"))?,
                    merge: RecordKindMerge::Replaced,
                })
            })
            .collect::<anyhow::Result<_>>()?;
        Ok(Self { specs, home })
    }
}

impl RecordKinds for TasksRecordKinds {
    type Applied = TasksApplied;

    fn kinds(&self) -> &[RecordKindSpec] {
        &self.specs
    }

    /// Project IDs, group names, and task IDs name the same records on every box, so a join
    /// renames nothing; the copy's records whose values differ are replaced.
    fn match_join(
        &self,
        source: &[RecordEnvelope],
        copy: &[RecordEnvelope],
    ) -> anyhow::Result<ModuleJoinMatch> {
        let source: BTreeMap<&RecordName, &RecordEnvelope> = source
            .iter()
            .filter(|record| TasksRecordKind::parse(record.name.kind.as_str()).is_some())
            .map(|record| (&record.name, record))
            .collect();
        let mut replaced: BTreeMap<RecordKindName, Vec<RecordName>> = BTreeMap::new();
        for record in copy
            .iter()
            .filter(|record| TasksRecordKind::parse(record.name.kind.as_str()).is_some())
        {
            if source
                .get(&record.name)
                .is_some_and(|held| held.value != record.value)
            {
                replaced
                    .entry(record.name.kind.clone())
                    .or_default()
                    .push(record.name.clone());
            }
        }
        Ok(ModuleJoinMatch {
            replaced,
            ..ModuleJoinMatch::default()
        })
    }
}

const LIVE_RECORDS: &str = "\
    SELECT 'tasks.project', id FROM tasks_projects \
    UNION ALL SELECT 'tasks.project_pause', id FROM tasks_projects \
    UNION ALL SELECT 'tasks.project_snapshot', id FROM tasks_projects \
    UNION ALL SELECT 'tasks.project_landing', id FROM tasks_projects WHERE landing_mode <> 'off' \
    UNION ALL SELECT 'tasks.task_number', id FROM tasks_projects \
        WHERE last_task_number IS NOT NULL \
    UNION ALL SELECT 'tasks.task_group', project_id || '/' || name FROM tasks_task_groups \
    UNION ALL SELECT 'tasks.task_group_member', \
        project_id || '-' || printf('%04d', task_number) FROM tasks_task_group_members \
    UNION ALL SELECT 'tasks.task_fold_choice', \
        project_id || '-' || printf('%04d', task_number) FROM tasks_task_fold_choices";

impl<C: ReplicaConnection> RecordKindReads<C> for TasksRecordKinds {
    async fn live_records(&self, connection: &mut C) -> anyhow::Result<Vec<RecordName>> {
        sqlx::query(LIVE_RECORDS)
            .fetch_all(connection.sqlite())
            .await
            .context("listing the tasks module's live records")?
            .iter()
            .map(|row| {
                RecordName::try_from_parts(row.try_get(0)?, row.try_get(1)?)
                    .context("naming a live tasks record")
            })
            .collect()
    }

    async fn read(
        &self,
        name: &RecordName,
        connection: &mut C,
    ) -> anyhow::Result<Option<EncodedRecordValue>> {
        let kind = TasksRecordKind::parse(name.kind.as_str())
            .with_context(|| format!("{name} is not one of the tasks module's kinds"))?;
        let bytes = read_value(kind, name.key.as_str(), &self.home, connection.sqlite()).await?;
        Ok(bytes.map(EncodedRecordValue::new))
    }
}

#[expect(clippy::too_many_lines, reason = "one arm reads each kind's value")]
async fn read_value(
    kind: TasksRecordKind,
    key: &str,
    home: &HomeDirectory,
    connection: &mut SqliteConnection,
) -> anyhow::Result<Option<Vec<u8>>> {
    let encoded = match kind {
        TasksRecordKind::Project => sqlx::query(
            "SELECT project.title, source.kind, source.value, project.tasks_kind, \
                 project.tasks_path, project.obsidian_vault, project.created_at \
             FROM tasks_projects AS project \
             LEFT JOIN tasks_project_sources AS source ON source.id = project.project_source_id \
             WHERE project.id = ?1",
        )
        .bind(key)
        .fetch_optional(connection)
        .await?
        .map(|row| -> anyhow::Result<_> {
            let source_kind: Option<String> = row.try_get(1)?;
            let source_value: Option<String> = row.try_get(2)?;
            let vault: Option<String> = row.try_get(5)?;
            Ok(encode_record_value(&ProjectRecordValue {
                title: row.try_get(0)?,
                source: source_kind.zip(source_value).map(|(kind, value)| {
                    ProjectSourceRecordValue {
                        kind,
                        value: home_relative_path(&value, home),
                    }
                }),
                tasks_kind: row.try_get(3)?,
                tasks_path: home_relative_path(&row.try_get::<String, _>(4)?, home),
                obsidian_vault: vault.map(|vault| home_relative_path(&vault, home)),
                created_at: row.try_get(6)?,
            })?)
        })
        .transpose()?,
        TasksRecordKind::ProjectPause => sqlx::query_scalar::<_, bool>(
            "SELECT paused_at IS NOT NULL FROM tasks_projects WHERE id = ?1",
        )
        .bind(key)
        .fetch_optional(connection)
        .await?
        .map(|paused| encode_record_value(&paused))
        .transpose()?,
        TasksRecordKind::ProjectSnapshot => sqlx::query_scalar::<_, bool>(
            "SELECT snapshot_enabled FROM tasks_projects WHERE id = ?1",
        )
        .bind(key)
        .fetch_optional(connection)
        .await?
        .map(|enabled| encode_record_value(&enabled))
        .transpose()?,
        TasksRecordKind::ProjectLanding => sqlx::query_as::<_, (String, Option<String>)>(
            "SELECT landing_mode, landing_command FROM tasks_projects \
             WHERE id = ?1 AND landing_mode <> 'off'",
        )
        .bind(key)
        .fetch_optional(connection)
        .await?
        .map(|(mode, command)| encode_record_value(&ProjectLandingRecordValue { mode, command }))
        .transpose()?,
        TasksRecordKind::TaskNumber => sqlx::query_scalar::<_, i64>(
            "SELECT last_task_number FROM tasks_projects \
             WHERE id = ?1 AND last_task_number IS NOT NULL",
        )
        .bind(key)
        .fetch_optional(connection)
        .await?
        .map(|number| encode_record_value(&number))
        .transpose()?,
        TasksRecordKind::TaskGroup => {
            let Some((project, group)) = key.split_once('/') else {
                return Ok(None);
            };
            sqlx::query_as::<_, (Option<String>,)>(
                "SELECT parent.name FROM tasks_task_groups AS task_group \
                 LEFT JOIN tasks_task_groups AS parent ON parent.id = task_group.parent_id \
                 WHERE task_group.project_id = ?1 AND task_group.name = ?2",
            )
            .bind(project)
            .bind(group)
            .fetch_optional(connection)
            .await?
            .map(|(parent,)| encode_record_value(&TaskGroupRecordValue { parent }))
            .transpose()?
        }
        TasksRecordKind::TaskGroupMember => {
            let Ok(task) = TaskId::try_new(key) else {
                return Ok(None);
            };
            sqlx::query_scalar::<_, String>(
                "SELECT task_group.name FROM tasks_task_group_members AS member \
                 JOIN tasks_task_groups AS task_group ON task_group.id = member.group_id \
                 WHERE member.project_id = ?1 AND member.task_number = ?2",
            )
            .bind(task.project_id().as_ref())
            .bind(i64::from(task.number()))
            .fetch_optional(connection)
            .await?
            .map(|group| encode_record_value(&TaskGroupMemberRecordValue { group }))
            .transpose()?
        }
        TasksRecordKind::TaskFoldChoice => {
            let Ok(task) = TaskId::try_new(key) else {
                return Ok(None);
            };
            sqlx::query_scalar::<_, bool>(
                "SELECT followup FROM tasks_task_fold_choices \
                 WHERE project_id = ?1 AND task_number = ?2",
            )
            .bind(task.project_id().as_ref())
            .bind(i64::from(task.number()))
            .fetch_optional(connection)
            .await?
            .map(|followup| encode_record_value(&TaskFoldChoiceRecordValue { followup }))
            .transpose()?
        }
    };
    Ok(encoded)
}

/// Writes \`path\` in the \`~/\` form when it lies below \`home\`.
#[must_use]
pub fn home_relative_path(path: &str, home: &HomeDirectory) -> String {
    let candidate = Path::new(path);
    if !candidate.is_absolute() {
        return path.to_owned();
    }
    let Ok(remainder) = candidate.strip_prefix(home.as_path()) else {
        return path.to_owned();
    };
    let parts = remainder
        .components()
        .map(|component| match component {
            Component::Normal(part) => part.to_str(),
            _ => None,
        })
        .collect::<Option<Vec<_>>>();
    match parts {
        Some(parts) if !parts.is_empty() => format!("~/{}", parts.join("/")),
        _ => path.to_owned(),
    }
}

type Applying = Result<TasksApplied, ReplicaApplyRefusal>;

impl<T: ReplicaConnection> RecordKindWrites<T> for TasksRecordKinds {
    async fn apply(
        &self,
        name: &RecordName,
        value: Option<&EncodedRecordValue>,
        version: Option<&ReplicaVersion>,
        tx: &mut T,
    ) -> anyhow::Result<Applying> {
        let Some(kind) = TasksRecordKind::parse(name.kind.as_str()) else {
            return Ok(Err(ReplicaApplyRefusal::Invalid(format!(
                "{name} names no record of the tasks module's"
            ))));
        };
        let key = name.key.as_str();
        let connection = tx.sqlite();
        let bytes = value.map(EncodedRecordValue::as_bytes);
        let applied = match kind {
            TasksRecordKind::Project => apply_project(key, bytes, version, connection).await?,
            TasksRecordKind::ProjectPause => {
                apply_project_flag(key, bytes, ProjectFlag::Paused, connection).await?
            }
            TasksRecordKind::ProjectSnapshot => {
                apply_project_flag(key, bytes, ProjectFlag::Snapshot, connection).await?
            }
            TasksRecordKind::ProjectLanding => apply_landing(key, bytes, connection).await?,
            TasksRecordKind::TaskNumber => apply_task_number(key, bytes, connection).await?,
            TasksRecordKind::TaskGroup => apply_group(key, bytes, connection).await?,
            TasksRecordKind::TaskGroupMember => apply_member(key, bytes, connection).await?,
            TasksRecordKind::TaskFoldChoice => apply_fold_choice(key, bytes, connection).await?,
        };
        Ok(applied.map(|()| TasksApplied { kind }))
    }

    fn rename_key(
        &self,
        rename: &RecordKeyRename,
        _tx: &mut T,
    ) -> impl std::future::Future<Output = anyhow::Result<()>> {
        std::future::ready(Err(anyhow::anyhow!(
            "the tasks module names {} the same on every box and renames no key",
            rename.kind
        )))
    }

    fn prepare_adoption(
        &self,
        _tx: &mut T,
    ) -> impl std::future::Future<Output = anyhow::Result<()>> {
        std::future::ready(Ok(()))
    }
}

fn decode<V: for<'de> serde::Deserialize<'de>>(bytes: &[u8]) -> Result<V, ReplicaApplyRefusal> {
    decode_record_value(bytes).map_err(|error| ReplicaApplyRefusal::Unreadable(error.to_string()))
}

fn invalid(error: impl std::fmt::Display) -> ReplicaApplyRefusal {
    ReplicaApplyRefusal::Invalid(error.to_string())
}

macro_rules! refuse {
    ($refusal:expr) => {
        match $refusal {
            Ok(value) => value,
            Err(refusal) => return Ok(Err(refusal)),
        }
    };
}

async fn project_exists(id: &str, connection: &mut SqliteConnection) -> anyhow::Result<bool> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM tasks_projects WHERE id = ?1)")
            .bind(id)
            .fetch_one(connection)
            .await?,
    )
}

/// The project a record names lacks here: its value waits for the project, and its tombstone has
/// nothing left to remove.
fn missing_project(id: &str, bytes: Option<&[u8]>) -> Applying {
    match bytes {
        Some(_) => Err(ReplicaApplyRefusal::MissingReference(format!(
            "project {id}"
        ))),
        None => Ok(TasksApplied {
            kind: TasksRecordKind::Project,
        }),
    }
}

async fn apply_project(
    key: &str,
    bytes: Option<&[u8]>,
    version: Option<&ReplicaVersion>,
    connection: &mut SqliteConnection,
) -> anyhow::Result<Result<(), ReplicaApplyRefusal>> {
    let id = refuse!(ProjectId::try_new(key).map_err(invalid));
    let Some(bytes) = bytes else {
        delete_project(id.as_ref(), version, connection).await?;
        return Ok(Ok(()));
    };
    let value: ProjectRecordValue = refuse!(decode(bytes));
    let title = refuse!(ProjectName::try_new(value.title).map_err(invalid));
    let source = match value.source {
        Some(source) => Some((
            refuse!(ProjectSourceKind::try_from(source.kind.as_str()).map_err(invalid)),
            refuse!(ProjectSourceValue::try_new(source.value).map_err(invalid)),
        )),
        None => None,
    };
    let tasks_kind =
        refuse!(ProjectTasksKind::try_from(value.tasks_kind.as_str()).map_err(invalid));
    let tasks_path = refuse!(ProjectTasksPath::try_new(value.tasks_path).map_err(invalid));
    let vault = match value.obsidian_vault {
        Some(vault) => Some(refuse!(ObsidianVault::try_new(vault).map_err(invalid))),
        None => None,
    };
    let created_at = refuse!(ProjectCreatedAt::try_new(value.created_at).map_err(invalid));
    let tasks_kind = tasks_kind.to_string();
    let clash: Option<String> = sqlx::query_scalar(
        "SELECT id FROM tasks_projects WHERE id <> ?1 \
         AND (title = ?2 COLLATE NOCASE OR (tasks_kind = ?3 AND tasks_path = ?4)) LIMIT 1",
    )
    .bind(id.as_ref())
    .bind(title.as_ref())
    .bind(&tasks_kind)
    .bind(tasks_path.as_ref())
    .fetch_optional(&mut *connection)
    .await?;
    if let Some(other) = clash {
        return Ok(Err(ReplicaApplyRefusal::Clash(format!(
            "project {other} has the title {title} or the task directory {} of project {id}; rename one of them",
            tasks_path.as_ref()
        ))));
    }
    let source_id = match source {
        Some((kind, value)) => {
            Some(source_id(&kind.to_string(), value.as_ref(), connection).await?)
        }
        None => None,
    };
    sqlx::query(
        "INSERT INTO tasks_projects \
             (id, project_source_id, title, tasks_kind, tasks_path, obsidian_vault, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) \
         ON CONFLICT (id) DO UPDATE SET \
             project_source_id = excluded.project_source_id, \
             title = excluded.title, \
             tasks_kind = excluded.tasks_kind, \
             tasks_path = excluded.tasks_path, \
             obsidian_vault = excluded.obsidian_vault, \
             created_at = excluded.created_at",
    )
    .bind(id.as_ref())
    .bind(source_id)
    .bind(title.as_ref())
    .bind(&tasks_kind)
    .bind(tasks_path.as_ref())
    .bind(vault.as_ref().map(AsRef::<str>::as_ref))
    .bind(created_at.as_ref())
    .execute(connection)
    .await?;
    Ok(Ok(()))
}

async fn source_id(
    kind: &str,
    value: &str,
    connection: &mut SqliteConnection,
) -> anyhow::Result<i64> {
    let held: Option<i64> =
        sqlx::query_scalar("SELECT id FROM tasks_project_sources WHERE kind = ?1 AND value = ?2")
            .bind(kind)
            .bind(value)
            .fetch_optional(&mut *connection)
            .await?;
    if let Some(id) = held {
        return Ok(id);
    }
    Ok(
        sqlx::query("INSERT INTO tasks_project_sources (kind, value) VALUES (?1, ?2)")
            .bind(kind)
            .bind(value)
            .execute(connection)
            .await?
            .last_insert_rowid(),
    )
}

/// Deletes a project, whose groups, members, and fold choices go with it, and gives each record
/// the deletion removes beyond the project's own the deletion's version.
async fn delete_project(
    id: &str,
    version: Option<&ReplicaVersion>,
    connection: &mut SqliteConnection,
) -> anyhow::Result<()> {
    let removed: Vec<(String, String)> = sqlx::query_as(
        "SELECT kind, key FROM ( \
             SELECT 'tasks.project_pause' AS kind, id AS key FROM tasks_projects WHERE id = ?1 \
             UNION ALL SELECT 'tasks.project_snapshot', id FROM tasks_projects WHERE id = ?1 \
             UNION ALL SELECT 'tasks.project_landing', id FROM tasks_projects \
                 WHERE id = ?1 AND landing_mode <> 'off' \
             UNION ALL SELECT 'tasks.task_number', id FROM tasks_projects \
                 WHERE id = ?1 AND last_task_number IS NOT NULL \
             UNION ALL SELECT 'tasks.task_group', project_id || '/' || name \
                 FROM tasks_task_groups WHERE project_id = ?1 \
             UNION ALL SELECT 'tasks.task_group_member', \
                 project_id || '-' || printf('%04d', task_number) \
                 FROM tasks_task_group_members WHERE project_id = ?1 \
             UNION ALL SELECT 'tasks.task_fold_choice', \
                 project_id || '-' || printf('%04d', task_number) \
                 FROM tasks_task_fold_choices WHERE project_id = ?1)",
    )
    .bind(id)
    .fetch_all(&mut *connection)
    .await?;
    sqlx::query("DELETE FROM tasks_projects WHERE id = ?1")
        .bind(id)
        .execute(&mut *connection)
        .await?;
    for (kind, key) in removed {
        match version {
            Some(version) => stamp_deleted_at(&kind, &key, version, connection).await?,
            None => stamp_local(&kind, &key, true, connection).await?,
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum ProjectFlag {
    Paused,
    Snapshot,
}

async fn apply_project_flag(
    key: &str,
    bytes: Option<&[u8]>,
    flag: ProjectFlag,
    connection: &mut SqliteConnection,
) -> anyhow::Result<Result<(), ReplicaApplyRefusal>> {
    if !project_exists(key, connection).await? {
        return Ok(missing_project(key, bytes).map(drop));
    }
    // A project's pause and snapshot setting live as long as the project.
    let Some(bytes) = bytes else {
        return Ok(Ok(()));
    };
    let set: bool = refuse!(decode(bytes));
    let statement = match flag {
        ProjectFlag::Paused => {
            "UPDATE tasks_projects SET paused_at = CASE WHEN ?1 \
                 THEN coalesce(paused_at, strftime('%Y-%m-%dT%H:%M:%fZ', 'now')) END \
             WHERE id = ?2"
        }
        ProjectFlag::Snapshot => "UPDATE tasks_projects SET snapshot_enabled = ?1 WHERE id = ?2",
    };
    sqlx::query(statement)
        .bind(set)
        .bind(key)
        .execute(connection)
        .await?;
    Ok(Ok(()))
}

async fn apply_landing(
    key: &str,
    bytes: Option<&[u8]>,
    connection: &mut SqliteConnection,
) -> anyhow::Result<Result<(), ReplicaApplyRefusal>> {
    if !project_exists(key, connection).await? {
        return Ok(missing_project(key, bytes).map(drop));
    }
    let (mode, command) = match bytes {
        None => ("off".to_owned(), None),
        Some(bytes) => {
            let landing: ProjectLandingRecordValue = refuse!(decode(bytes));
            let command = match landing.command {
                Some(command) => Some(refuse!(
                    ProjectLandingCommand::try_new(command).map_err(invalid)
                )),
                None => None,
            };
            match (landing.mode.as_str(), &command) {
                ("builtin", None) | ("command", Some(_)) => {}
                _ => {
                    return Ok(Err(invalid(format!(
                        "landing mode {} does not match its command",
                        landing.mode
                    ))));
                }
            }
            (landing.mode, command)
        }
    };
    sqlx::query("UPDATE tasks_projects SET landing_mode = ?1, landing_command = ?2 WHERE id = ?3")
        .bind(mode)
        .bind(command.as_ref().map(AsRef::<str>::as_ref))
        .bind(key)
        .execute(connection)
        .await?;
    Ok(Ok(()))
}

/// Task-number counters merge by maximum, so an ID either box allocated is never reused.
async fn apply_task_number(
    key: &str,
    bytes: Option<&[u8]>,
    connection: &mut SqliteConnection,
) -> anyhow::Result<Result<(), ReplicaApplyRefusal>> {
    if !project_exists(key, connection).await? {
        return Ok(missing_project(key, bytes).map(drop));
    }
    let Some(bytes) = bytes else {
        return Ok(Ok(()));
    };
    let number: u16 = refuse!(decode(bytes));
    if number > 9999 {
        return Ok(Err(invalid(format!("task number {number} exceeds 9999"))));
    }
    sqlx::query(
        "UPDATE tasks_projects \
         SET last_task_number = max(coalesce(last_task_number, 0), ?1) WHERE id = ?2",
    )
    .bind(i64::from(number))
    .bind(key)
    .execute(connection)
    .await?;
    Ok(Ok(()))
}

fn group_key(key: &str) -> Result<(ProjectId, TaskGroupName), ReplicaApplyRefusal> {
    let (project, name) = key
        .split_once('/')
        .ok_or_else(|| invalid(format!("group key {key} lacks its project")))?;
    Ok((
        ProjectId::try_new(project).map_err(invalid)?,
        TaskGroupName::try_new(name).map_err(invalid)?,
    ))
}

async fn group_id(
    project: &str,
    name: &str,
    connection: &mut SqliteConnection,
) -> anyhow::Result<Option<i64>> {
    Ok(
        sqlx::query_scalar("SELECT id FROM tasks_task_groups WHERE project_id = ?1 AND name = ?2")
            .bind(project)
            .bind(name)
            .fetch_optional(connection)
            .await?,
    )
}

async fn apply_group(
    key: &str,
    bytes: Option<&[u8]>,
    connection: &mut SqliteConnection,
) -> anyhow::Result<Result<(), ReplicaApplyRefusal>> {
    let (project, name) = refuse!(group_key(key));
    let project = project.as_ref();
    if !project_exists(project, connection).await? {
        return Ok(missing_project(project, bytes).map(drop));
    }
    let Some(bytes) = bytes else {
        let Some(id) = group_id(project, name.as_ref(), connection).await? else {
            return Ok(Ok(()));
        };
        // Its children become roots and its members ungrouped, as new writes of this box.
        with_local_stamps(connection, async |connection| {
            sqlx::query("UPDATE tasks_task_groups SET parent_id = NULL WHERE parent_id = ?1")
                .bind(id)
                .execute(&mut *connection)
                .await?;
            sqlx::query("DELETE FROM tasks_task_group_members WHERE group_id = ?1")
                .bind(id)
                .execute(connection)
                .await?;
            Ok(())
        })
        .await?;
        sqlx::query("DELETE FROM tasks_task_groups WHERE id = ?1")
            .bind(id)
            .execute(connection)
            .await?;
        return Ok(Ok(()));
    };
    let value: TaskGroupRecordValue = refuse!(decode(bytes));
    let parent = match value.parent {
        Some(parent) => Some(refuse!(TaskGroupName::try_new(parent).map_err(invalid))),
        None => None,
    };
    let parent_id = match &parent {
        Some(parent) if *parent != name => {
            match group_id(project, parent.as_ref(), connection).await? {
                Some(id) => Some(id),
                None => {
                    return Ok(Err(ReplicaApplyRefusal::MissingReference(format!(
                        "group {project}/{parent}"
                    ))));
                }
            }
        }
        _ => None,
    };
    sqlx::query(
        "INSERT INTO tasks_task_groups (project_id, name, parent_id) VALUES (?1, ?2, ?3) \
         ON CONFLICT (project_id, name) DO UPDATE SET parent_id = excluded.parent_id",
    )
    .bind(project)
    .bind(name.as_ref())
    .bind(parent_id)
    .execute(&mut *connection)
    .await?;
    if parent.as_ref() == Some(&name) {
        // A group that names itself as its parent is a cycle of one, which repairs to a root.
        stamp_local(TasksRecordKind::TaskGroup.as_str(), key, false, connection).await?;
    }
    repair_groups(project, connection).await?;
    Ok(Ok(()))
}

/// Repairs the project's groups into a tree within the nesting limit, as new writes of this box.
async fn repair_groups(project: &str, connection: &mut SqliteConnection) -> anyhow::Result<()> {
    let rows: Vec<(String, Option<String>)> = sqlx::query_as(
        "SELECT task_group.name, parent.name FROM tasks_task_groups AS task_group \
         LEFT JOIN tasks_task_groups AS parent ON parent.id = task_group.parent_id \
         WHERE task_group.project_id = ?1",
    )
    .bind(project)
    .fetch_all(&mut *connection)
    .await?;
    let mut parents = BTreeMap::new();
    for (name, parent) in rows {
        parents.insert(
            TaskGroupName::try_new(name).context("reading a stored group name")?,
            parent
                .map(TaskGroupName::try_new)
                .transpose()
                .context("reading a stored group name")?,
        );
    }
    let before = parents.clone();
    if repair_group_tree(&mut parents) == 0 {
        return Ok(());
    }
    let detached: HashSet<&TaskGroupName> = parents
        .iter()
        .filter(|(name, parent)| before.get(*name) != Some(*parent))
        .map(|(name, _)| name)
        .collect();
    with_local_stamps(connection, async |connection| {
        for name in detached {
            sqlx::query(
                "UPDATE tasks_task_groups SET parent_id = NULL \
                 WHERE project_id = ?1 AND name = ?2",
            )
            .bind(project)
            .bind(name.as_ref())
            .execute(&mut *connection)
            .await?;
        }
        Ok(())
    })
    .await
}

fn task_key(key: &str) -> Result<TaskId, ReplicaApplyRefusal> {
    TaskId::try_new(key).map_err(invalid)
}

async fn apply_member(
    key: &str,
    bytes: Option<&[u8]>,
    connection: &mut SqliteConnection,
) -> anyhow::Result<Result<(), ReplicaApplyRefusal>> {
    let task = refuse!(task_key(key));
    let project = task.project_id().as_ref();
    let number = i64::from(task.number());
    let Some(bytes) = bytes else {
        sqlx::query(
            "DELETE FROM tasks_task_group_members WHERE project_id = ?1 AND task_number = ?2",
        )
        .bind(project)
        .bind(number)
        .execute(connection)
        .await?;
        return Ok(Ok(()));
    };
    if !project_exists(project, connection).await? {
        return Ok(missing_project(project, Some(bytes)).map(drop));
    }
    let member: TaskGroupMemberRecordValue = refuse!(decode(bytes));
    let Some(group) = group_id(project, &member.group, connection).await? else {
        return Ok(Err(ReplicaApplyRefusal::MissingReference(format!(
            "group {project}/{}",
            member.group
        ))));
    };
    sqlx::query(
        "INSERT INTO tasks_task_group_members (project_id, task_number, group_id) \
         VALUES (?1, ?2, ?3) \
         ON CONFLICT (project_id, task_number) DO UPDATE SET group_id = excluded.group_id",
    )
    .bind(project)
    .bind(number)
    .bind(group)
    .execute(connection)
    .await?;
    Ok(Ok(()))
}

async fn apply_fold_choice(
    key: &str,
    bytes: Option<&[u8]>,
    connection: &mut SqliteConnection,
) -> anyhow::Result<Result<(), ReplicaApplyRefusal>> {
    let task = refuse!(task_key(key));
    let project = task.project_id().as_ref();
    let number = i64::from(task.number());
    let Some(bytes) = bytes else {
        sqlx::query(
            "DELETE FROM tasks_task_fold_choices WHERE project_id = ?1 AND task_number = ?2",
        )
        .bind(project)
        .bind(number)
        .execute(connection)
        .await?;
        return Ok(Ok(()));
    };
    if !project_exists(project, connection).await? {
        return Ok(missing_project(project, Some(bytes)).map(drop));
    }
    let choice: TaskFoldChoiceRecordValue = refuse!(decode(bytes));
    sqlx::query(
        "INSERT INTO tasks_task_fold_choices (project_id, task_number, followup) \
         VALUES (?1, ?2, ?3) \
         ON CONFLICT (project_id, task_number) DO UPDATE SET followup = excluded.followup",
    )
    .bind(project)
    .bind(number)
    .bind(choice.followup)
    .execute(connection)
    .await?;
    Ok(Ok(()))
}

/// Runs \`writes\` with the capture triggers stamping as for a local write, also while a page
/// applies.
async fn with_local_stamps(
    connection: &mut SqliteConnection,
    writes: impl AsyncFnOnce(&mut SqliteConnection) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    let applying: Option<bool> = sqlx::query_scalar("SELECT applying = 1 FROM replica_store")
        .fetch_optional(&mut *connection)
        .await
        .context("reading whether a page applies")?;
    sqlx::query("UPDATE replica_store SET applying = 0")
        .execute(&mut *connection)
        .await
        .context("letting local stamps through")?;
    let written = writes(&mut *connection).await;
    if let Some(applying) = applying {
        sqlx::query("UPDATE replica_store SET applying = ?1")
            .bind(applying)
            .execute(connection)
            .await
            .context("resuming a page's application")?;
    }
    written
}

/// Stamps a record as a local write would.
async fn stamp_local(
    kind: &str,
    key: &str,
    deleted: bool,
    connection: &mut SqliteConnection,
) -> anyhow::Result<()> {
    with_local_stamps(connection, async |connection| {
        sqlx::query("INSERT INTO replica_touch (kind, key, deleted) VALUES (?1, ?2, ?3)")
            .bind(kind)
            .bind(key)
            .bind(deleted)
            .execute(connection)
            .await
            .context("stamping a tasks record")?;
        Ok(())
    })
    .await
}

/// Gives a record a deletion removed \`version\` as a tombstone at the next place in the change
/// sequence, unless it holds a later version.
async fn stamp_deleted_at(
    kind: &str,
    key: &str,
    version: &ReplicaVersion,
    connection: &mut SqliteConnection,
) -> anyhow::Result<()> {
    let Ok(record_key) = RecordKey::try_new(key.to_owned()) else {
        return Ok(());
    };
    sqlx::query("UPDATE replica_store SET sync_rev = sync_rev + 1")
        .execute(&mut *connection)
        .await
        .context("advancing the replica change sequence")?;
    sqlx::query(
        "INSERT INTO replica_record \
         (kind, key, version_hlc, version_machine, sync_rev, deleted) \
         SELECT ?1, ?2, ?3, ?4, sync_rev, 1 FROM replica_store WHERE true \
         ON CONFLICT (kind, key) DO UPDATE SET \
             version_hlc = CASE WHEN (excluded.version_hlc, excluded.version_machine) \
                 > (version_hlc, version_machine) THEN excluded.version_hlc ELSE version_hlc END, \
             version_machine = CASE WHEN (excluded.version_hlc, excluded.version_machine) \
                 > (version_hlc, version_machine) \
                 THEN excluded.version_machine ELSE version_machine END, \
             sync_rev = excluded.sync_rev, \
             deleted = CASE WHEN (excluded.version_hlc, excluded.version_machine) \
                 > (version_hlc, version_machine) THEN 1 ELSE deleted END",
    )
    .bind(kind)
    .bind(record_key.as_str())
    .bind(version.hlc.get())
    .bind(version.machine.as_ref())
    .execute(connection)
    .await
    .context("stamping a removed tasks record at a peer's version")?;
    Ok(())
}

#[cfg(test)]
mod tests;
