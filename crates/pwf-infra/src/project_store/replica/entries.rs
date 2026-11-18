//! Stores versioned replica entries as one row per resource, with each value as JSON.

use std::{collections::BTreeMap, fmt::Display};

use anyhow::Context as _;
use pwf_application::replication::merge::DroppedEntries;
use pwf_models::{
    change::BoxName,
    project::{
        ObsidianVault, ProjectCreatedAt, ProjectLanding, ProjectLandingCommand, ProjectName,
        ProjectSource, ProjectSourceKind, ProjectSourceValue, ProjectTasks, ProjectTasksKind,
        ProjectTasksPath,
    },
    replication::{HybridTimestamp, ReplicaVersion},
    task::{FoldChoice, TaskId},
};
use pwf_wire::replication::{
    ProjectReplica, ReplicaEntries, TaskGroupKey, TaskGroupReplica, Versioned,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sqlx::{Sqlite, Transaction};

use super::values::{group_name, project_id};

const PROJECT: &str = "project";
const PROJECT_PAUSE: &str = "project_pause";
const PROJECT_SNAPSHOT: &str = "project_snapshot";
const PROJECT_LANDING: &str = "project_landing";
const TASK_GROUP: &str = "task_group";
const TASK_GROUP_MEMBER: &str = "task_group_member";
const TASK_FOLD_CHOICE: &str = "task_fold_choice";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredProject {
    title: String,
    source: Option<StoredSource>,
    tasks_kind: String,
    tasks_path: String,
    obsidian_vault: Option<String>,
    created_at: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredSource {
    kind: String,
    value: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, tag = "mode", rename_all = "snake_case")]
enum StoredLanding {
    Off,
    Builtin,
    Command { command: String },
}

impl StoredLanding {
    fn new(landing: &ProjectLanding) -> Self {
        match landing {
            ProjectLanding::Off => Self::Off,
            ProjectLanding::Builtin => Self::Builtin,
            ProjectLanding::Command(command) => Self::Command {
                command: command.to_string(),
            },
        }
    }
}

impl TryFrom<StoredLanding> for ProjectLanding {
    type Error = anyhow::Error;

    fn try_from(stored: StoredLanding) -> anyhow::Result<Self> {
        Ok(match stored {
            StoredLanding::Off => Self::Off,
            StoredLanding::Builtin => Self::Builtin,
            StoredLanding::Command { command } => {
                Self::Command(ProjectLandingCommand::try_new(command)?)
            }
        })
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredTaskGroup {
    parent: Option<String>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredMember {
    group: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredFoldChoice {
    followup: bool,
}

impl StoredProject {
    fn new(project: &ProjectReplica) -> Self {
        Self {
            title: project.title.to_string(),
            source: project.source.as_ref().map(|source| StoredSource {
                kind: source.kind().to_string(),
                value: source.value().to_string(),
            }),
            tasks_kind: project.tasks.kind().to_string(),
            tasks_path: project.tasks.path().to_string(),
            obsidian_vault: project.obsidian_vault.as_ref().map(ToString::to_string),
            created_at: project.created_at.to_string(),
        }
    }
}

impl TryFrom<StoredProject> for ProjectReplica {
    type Error = anyhow::Error;

    fn try_from(stored: StoredProject) -> anyhow::Result<Self> {
        Ok(Self {
            title: ProjectName::try_new(stored.title)?,
            source: stored
                .source
                .map(|source| {
                    anyhow::Ok(ProjectSource::new(
                        ProjectSourceKind::try_from(source.kind.as_str())?,
                        ProjectSourceValue::try_new(source.value)?,
                    ))
                })
                .transpose()?,
            tasks: ProjectTasks::new(
                ProjectTasksKind::try_from(stored.tasks_kind.as_str())?,
                ProjectTasksPath::try_new(stored.tasks_path)?,
            ),
            obsidian_vault: stored
                .obsidian_vault
                .map(ObsidianVault::try_new)
                .transpose()?,
            created_at: ProjectCreatedAt::try_new(stored.created_at)?,
        })
    }
}

/// Reads every entry; a stored entry this release cannot decode is an error rather than an
/// absence, because treating it as absent would let a merge resurrect a removed resource.
pub(super) async fn read(
    transaction: &mut Transaction<'_, Sqlite>,
) -> anyhow::Result<ReplicaEntries> {
    let rows = sqlx::query!(
        r#"SELECT collection AS "collection!", resource_key AS "resource_key!", value,
            version_clock AS "version_clock!", version_origin
        FROM replica_entries"#
    )
    .fetch_all(&mut **transaction)
    .await?;
    let mut entries = ReplicaEntries::default();
    for row in rows {
        let version = ReplicaVersion::new(
            HybridTimestamp::new(u64::try_from(row.version_clock)?),
            row.version_origin
                .as_deref()
                .map(BoxName::try_new)
                .transpose()?,
        );
        let key = row.resource_key.as_str();
        let value = row.value.as_deref();
        let context = || format!("stored {} entry {key:?} is invalid", row.collection);
        match row.collection.as_str() {
            PROJECT => {
                let value = decode_project(value).with_context(context)?;
                entries
                    .projects
                    .insert(project_id(key)?, Versioned { version, value });
            }
            PROJECT_PAUSE => {
                let value = decode::<bool>(value).with_context(context)?;
                entries
                    .project_pauses
                    .insert(project_id(key)?, Versioned { version, value });
            }
            PROJECT_SNAPSHOT => {
                let value = decode::<bool>(value).with_context(context)?;
                entries
                    .project_snapshots
                    .insert(project_id(key)?, Versioned { version, value });
            }
            PROJECT_LANDING => {
                let value = decode::<StoredLanding>(value)
                    .and_then(|stored| stored.map(ProjectLanding::try_from).transpose())
                    .with_context(context)?;
                entries
                    .project_landings
                    .insert(project_id(key)?, Versioned { version, value });
            }
            TASK_GROUP => {
                let (project, name) = key.split_once('/').with_context(context)?;
                let value = decode_task_group(value).with_context(context)?;
                let key = TaskGroupKey {
                    project: project_id(project)?,
                    name: group_name(name)?,
                };
                entries
                    .task_groups
                    .insert(key, Versioned { version, value });
            }
            TASK_GROUP_MEMBER => {
                let value = decode::<StoredMember>(value)
                    .and_then(|stored| stored.map(|member| group_name(&member.group)).transpose())
                    .with_context(context)?;
                entries
                    .task_group_members
                    .insert(task_id(key)?, Versioned { version, value });
            }
            TASK_FOLD_CHOICE => {
                let value = decode::<StoredFoldChoice>(value)
                    .with_context(context)?
                    .map(|stored| FoldChoice::from_followup(stored.followup));
                entries
                    .task_fold_choices
                    .insert(task_id(key)?, Versioned { version, value });
            }
            other => anyhow::bail!("stored replica collection {other:?} is unknown"),
        }
    }
    Ok(entries)
}

pub(super) async fn write(
    transaction: &mut Transaction<'_, Sqlite>,
    entries: &ReplicaEntries,
) -> anyhow::Result<()> {
    let rows = encode(PROJECT, &entries.projects, StoredProject::new)?
        .into_iter()
        .chain(encode(PROJECT_PAUSE, &entries.project_pauses, |paused| {
            *paused
        })?)
        .chain(encode(
            PROJECT_SNAPSHOT,
            &entries.project_snapshots,
            |enabled| *enabled,
        )?)
        .chain(encode(
            PROJECT_LANDING,
            &entries.project_landings,
            StoredLanding::new,
        )?)
        .chain(encode(TASK_GROUP, &entries.task_groups, |group| {
            StoredTaskGroup {
                parent: group.parent.as_ref().map(ToString::to_string),
            }
        })?)
        .chain(encode(
            TASK_GROUP_MEMBER,
            &entries.task_group_members,
            |group| StoredMember {
                group: group.to_string(),
            },
        )?)
        .chain(encode(
            TASK_FOLD_CHOICE,
            &entries.task_fold_choices,
            |choice| StoredFoldChoice {
                followup: choice.is_followup(),
            },
        )?);
    for row in rows {
        sqlx::query!(
            "INSERT INTO replica_entries (collection, resource_key, value, version_clock, version_origin)
            VALUES (?, ?, ?, ?, ?)
            ON CONFLICT (collection, resource_key) DO UPDATE SET
                value = excluded.value,
                version_clock = excluded.version_clock,
                version_origin = excluded.version_origin",
            row.collection,
            row.key,
            row.value,
            row.clock,
            row.origin,
        )
        .execute(&mut **transaction)
        .await?;
    }
    Ok(())
}

pub(super) async fn delete(
    transaction: &mut Transaction<'_, Sqlite>,
    dropped: &DroppedEntries,
) -> anyhow::Result<()> {
    let keys = dropped
        .projects
        .iter()
        .map(|key| (PROJECT, key.to_string()))
        .chain(
            dropped
                .project_pauses
                .iter()
                .map(|key| (PROJECT_PAUSE, key.to_string())),
        )
        .chain(
            dropped
                .project_snapshots
                .iter()
                .map(|key| (PROJECT_SNAPSHOT, key.to_string())),
        )
        .chain(
            dropped
                .project_landings
                .iter()
                .map(|key| (PROJECT_LANDING, key.to_string())),
        )
        .chain(
            dropped
                .task_groups
                .iter()
                .map(|key| (TASK_GROUP, key.to_string())),
        )
        .chain(
            dropped
                .task_group_members
                .iter()
                .map(|key| (TASK_GROUP_MEMBER, key.to_string())),
        )
        .chain(
            dropped
                .task_fold_choices
                .iter()
                .map(|key| (TASK_FOLD_CHOICE, key.to_string())),
        );
    for (collection, key) in keys {
        sqlx::query!(
            "DELETE FROM replica_entries WHERE collection = ? AND resource_key = ?",
            collection,
            key,
        )
        .execute(&mut **transaction)
        .await?;
    }
    Ok(())
}

struct EntryRow {
    collection: &'static str,
    key: String,
    value: Option<String>,
    clock: i64,
    origin: Option<String>,
}

fn encode<K: Display, V, S: Serialize>(
    collection: &'static str,
    entries: &BTreeMap<K, Versioned<V>>,
    stored: impl for<'value> Fn(&'value V) -> S,
) -> anyhow::Result<Vec<EntryRow>> {
    entries
        .iter()
        .map(|(key, entry)| {
            Ok(EntryRow {
                collection,
                key: key.to_string(),
                value: entry
                    .value
                    .as_ref()
                    .map(|value| serde_json::to_string(&stored(value)))
                    .transpose()?,
                clock: i64::try_from(entry.version.timestamp().get())?,
                origin: entry.version.origin().map(ToString::to_string),
            })
        })
        .collect()
}

fn decode_project(value: Option<&str>) -> anyhow::Result<Option<ProjectReplica>> {
    decode::<StoredProject>(value)?
        .map(ProjectReplica::try_from)
        .transpose()
}

fn decode_task_group(value: Option<&str>) -> anyhow::Result<Option<TaskGroupReplica>> {
    let Some(stored) = decode::<StoredTaskGroup>(value)? else {
        return Ok(None);
    };
    Ok(Some(TaskGroupReplica {
        parent: stored.parent.as_deref().map(group_name).transpose()?,
    }))
}

fn decode<T: DeserializeOwned>(value: Option<&str>) -> anyhow::Result<Option<T>> {
    value
        .map(serde_json::from_str)
        .transpose()
        .map_err(Into::into)
}

fn task_id(raw: &str) -> anyhow::Result<TaskId> {
    TaskId::try_new(raw).with_context(|| format!("stored task ID {raw:?} is invalid"))
}
