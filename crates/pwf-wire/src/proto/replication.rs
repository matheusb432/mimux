//! Explicit protobuf mappings for registry replication between boxes.

use std::{
    collections::{BTreeMap, btree_map::Entry},
    fmt::Display,
    str::FromStr,
};

use pwf_models::{
    change::BoxName,
    project::{
        ObsidianVault, ProjectCreatedAt, ProjectId, ProjectLanding, ProjectName, ProjectSource,
        ProjectSourceKind, ProjectSourceValue, ProjectTasks, ProjectTasksKind, ProjectTasksPath,
    },
    replication::{HybridTimestamp, ReplicaVersion},
    task::{FoldChoice, TaskGroupName, TaskId},
};
use tonic::Status;

use super::{fold_choice_value, parse};
use crate::{
    pb,
    replication::{
        ProjectReplica, ReplicaEntries, ReplicaState, TaskGroupKey, TaskGroupReplica, Versioned,
    },
    task::claim::{Claimant, TaskClaim},
};

/// Bounds the resources one peer response may carry, beyond the transport's byte limit.
pub const REPLICA_ENTRIES_MAX: usize = 200_000;
/// Bounds the live claims one peer notice may carry.
pub const REPLICA_CLAIMS_MAX: usize = 10_000;
const TASK_NUMBER_MAX: u32 = 9999;

/// Reports a peer response that does not describe a valid replicated state.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("peer replica state has an invalid {field}: {reason}")]
pub struct DecodeReplicaStateError {
    field: &'static str,
    reason: String,
}

fn invalid(field: &'static str, reason: impl Display) -> DecodeReplicaStateError {
    DecodeReplicaStateError {
        field,
        reason: reason.to_string(),
    }
}

fn decode<T>(field: &'static str, value: &str) -> Result<T, DecodeReplicaStateError>
where
    T: FromStr,
    T::Err: Display,
{
    value.parse().map_err(|error| invalid(field, error))
}

/// Parses the requesting box from `GetReplicaState` and `WatchReplicaChanges`.
pub fn replica_requester(box_name: &str) -> Result<BoxName, Status> {
    parse("box_name", box_name)
}

#[must_use]
pub fn get_replica_state_response(state: ReplicaState) -> pb::GetReplicaStateResponse {
    let ReplicaState {
        box_name,
        seed_pending,
        entries,
        task_sequences,
    } = state;
    pb::GetReplicaStateResponse {
        box_name: box_name.into_inner(),
        seed_pending,
        projects: entries
            .projects
            .into_iter()
            .map(|(id, entry)| pb::ReplicaProject {
                id: id.into_inner(),
                version: Some(version_message(entry.version)),
                fields: entry.value.map(project_fields_message),
            })
            .collect(),
        task_groups: entries
            .task_groups
            .into_iter()
            .map(|(key, entry)| pb::ReplicaTaskGroup {
                project_id: key.project.into_inner(),
                name: key.name.into_inner(),
                version: Some(version_message(entry.version)),
                fields: entry.value.map(|group| pb::ReplicaTaskGroupFields {
                    parent: group.parent.map(TaskGroupName::into_inner),
                }),
            })
            .collect(),
        task_group_members: entries
            .task_group_members
            .into_iter()
            .map(|(task, entry)| pb::ReplicaTaskGroupMember {
                task_id: task.into_string(),
                version: Some(version_message(entry.version)),
                group: entry.value.map(TaskGroupName::into_inner),
            })
            .collect(),
        task_fold_choices: entries
            .task_fold_choices
            .into_iter()
            .map(|(task, entry)| pb::ReplicaTaskFoldChoice {
                task_id: task.into_string(),
                version: Some(version_message(entry.version)),
                choice: entry
                    .value
                    .map_or(pb::TaskFoldChoice::Unspecified as i32, fold_choice_value),
            })
            .collect(),
        task_sequences: task_sequences
            .into_iter()
            .map(|(project, number)| pb::ReplicaTaskSequence {
                project_id: project.into_inner(),
                last_task_number: u32::from(number),
            })
            .collect(),
        project_pauses: project_flag_messages(entries.project_pauses),
        project_snapshots: project_flag_messages(entries.project_snapshots),
        project_landings: entries
            .project_landings
            .into_iter()
            .map(|(project, entry)| pb::ReplicaProjectLanding {
                project_id: project.into_inner(),
                version: Some(version_message(entry.version)),
                landing: entry.value.map(Into::into),
            })
            .collect(),
    }
}

fn project_flag_messages(
    flags: BTreeMap<ProjectId, Versioned<bool>>,
) -> Vec<pb::ReplicaProjectFlag> {
    flags
        .into_iter()
        .map(|(project, entry)| pb::ReplicaProjectFlag {
            project_id: project.into_inner(),
            version: Some(version_message(entry.version)),
            value: entry.value,
        })
        .collect()
}

fn decode_project_flags(
    field: &'static str,
    flags: Vec<pb::ReplicaProjectFlag>,
) -> Result<BTreeMap<ProjectId, Versioned<bool>>, DecodeReplicaStateError> {
    let mut decoded = BTreeMap::new();
    for flag in flags {
        let project = decode::<ProjectId>(field, &flag.project_id)?;
        let entry = Versioned {
            version: decode_version(flag.version)?,
            value: flag.value,
        };
        insert_unique(&mut decoded, field, project, entry)?;
    }
    Ok(decoded)
}

fn decode_project_landings(
    landings: Vec<pb::ReplicaProjectLanding>,
) -> Result<BTreeMap<ProjectId, Versioned<ProjectLanding>>, DecodeReplicaStateError> {
    let mut decoded = BTreeMap::new();
    for landing in landings {
        let project = decode::<ProjectId>("project landing", &landing.project_id)?;
        let entry = Versioned {
            version: decode_version(landing.version)?,
            value: landing
                .landing
                .map(ProjectLanding::try_from)
                .transpose()
                .map_err(|error| invalid("project landing", error))?,
        };
        insert_unique(&mut decoded, "project landing", project, entry)?;
    }
    Ok(decoded)
}

/// Decodes a peer's state, rejecting repeated resources and invalid values.
pub fn decode_get_replica_state_response(
    response: pb::GetReplicaStateResponse,
) -> Result<ReplicaState, DecodeReplicaStateError> {
    let pb::GetReplicaStateResponse {
        box_name,
        seed_pending,
        projects,
        task_groups,
        task_group_members,
        task_fold_choices,
        task_sequences,
        project_pauses,
        project_snapshots,
        project_landings,
    } = response;
    let count = projects.len()
        + project_pauses.len()
        + project_snapshots.len()
        + project_landings.len()
        + task_groups.len()
        + task_group_members.len()
        + task_fold_choices.len()
        + task_sequences.len();
    if count > REPLICA_ENTRIES_MAX {
        return Err(invalid(
            "entry count",
            format!("{count} exceeds {REPLICA_ENTRIES_MAX}"),
        ));
    }
    let mut entries = ReplicaEntries {
        project_pauses: decode_project_flags("project pause", project_pauses)?,
        project_snapshots: decode_project_flags("project snapshot setting", project_snapshots)?,
        project_landings: decode_project_landings(project_landings)?,
        ..ReplicaEntries::default()
    };
    for project in projects {
        let id = decode::<ProjectId>("project id", &project.id)?;
        let entry = Versioned {
            version: decode_version(project.version)?,
            value: project.fields.map(decode_project_fields).transpose()?,
        };
        insert_unique(&mut entries.projects, "project id", id, entry)?;
    }
    entries.task_groups = decode_task_groups(task_groups)?;
    for member in task_group_members {
        let task = decode_task_id("task group member", &member.task_id)?;
        let entry = Versioned {
            version: decode_version(member.version)?,
            value: member
                .group
                .map(|group| decode("task group member group", &group))
                .transpose()?,
        };
        insert_unique(
            &mut entries.task_group_members,
            "task group member",
            task,
            entry,
        )?;
    }
    for fold in task_fold_choices {
        let task = decode_task_id("task fold choice", &fold.task_id)?;
        let entry = Versioned {
            version: decode_version(fold.version)?,
            value: decode_fold_choice(fold.choice)?,
        };
        insert_unique(
            &mut entries.task_fold_choices,
            "task fold choice",
            task,
            entry,
        )?;
    }
    let sequences = decode_task_sequences(task_sequences)?;
    Ok(ReplicaState {
        box_name: decode("box name", &box_name)?,
        seed_pending,
        entries,
        task_sequences: sequences,
    })
}

fn decode_task_groups(
    task_groups: Vec<pb::ReplicaTaskGroup>,
) -> Result<BTreeMap<TaskGroupKey, Versioned<TaskGroupReplica>>, DecodeReplicaStateError> {
    let mut decoded = BTreeMap::new();
    for group in task_groups {
        let key = TaskGroupKey {
            project: decode("task group project id", &group.project_id)?,
            name: decode("task group name", &group.name)?,
        };
        let parent = match group.fields {
            Some(fields) => Some(
                fields
                    .parent
                    .map(|parent| decode("task group parent", &parent))
                    .transpose()?,
            ),
            None => None,
        };
        let entry = Versioned {
            version: decode_version(group.version)?,
            value: parent.map(|parent| TaskGroupReplica { parent }),
        };
        insert_unique(&mut decoded, "task group", key, entry)?;
    }
    Ok(decoded)
}

fn decode_task_sequences(
    task_sequences: Vec<pb::ReplicaTaskSequence>,
) -> Result<BTreeMap<ProjectId, u16>, DecodeReplicaStateError> {
    let mut sequences = BTreeMap::new();
    for sequence in task_sequences {
        let project = decode::<ProjectId>("task sequence project id", &sequence.project_id)?;
        let number = u16::try_from(sequence.last_task_number)
            .ok()
            .filter(|number| u32::from(*number) <= TASK_NUMBER_MAX)
            .ok_or_else(|| invalid("task sequence", "exceeds the four-digit task ID range"))?;
        insert_unique(&mut sequences, "task sequence", project, number)?;
    }
    Ok(sequences)
}

#[must_use]
pub fn replica_claims_notice(claims: Vec<TaskClaim>) -> pb::WatchReplicaChangesResponse {
    pb::WatchReplicaChangesResponse {
        event: Some(pb::watch_replica_changes_response::Event::Claims(
            pb::ReplicaClaims {
                claims: claims.into_iter().map(Into::into).collect(),
            },
        )),
    }
}

/// Decodes a peer's live claims by task, rejecting repeated tasks and invalid values.
pub fn decode_replica_claims(
    claims: pb::ReplicaClaims,
) -> Result<BTreeMap<TaskId, TaskClaim>, DecodeReplicaStateError> {
    let count = claims.claims.len();
    if count > REPLICA_CLAIMS_MAX {
        return Err(invalid(
            "claim count",
            format!("{count} exceeds {REPLICA_CLAIMS_MAX}"),
        ));
    }
    let mut decoded = BTreeMap::new();
    for claim in claims.claims {
        let claim = TaskClaim {
            task_id: decode_task_id("claim task id", &claim.task_id)?,
            claimant: Claimant {
                agent: decode("claim agent", &claim.agent)?,
                box_name: claim
                    .box_name
                    .map(|box_name| decode("claim box name", &box_name))
                    .transpose()?,
                session_id: claim
                    .session_id
                    .map(|session_id| decode("claim session id", &session_id))
                    .transpose()?,
                conversation_id: claim
                    .conversation_id
                    .map(|conversation_id| decode("claim conversation id", &conversation_id))
                    .transpose()?,
            },
            claimed_at: decode("claim time", &claim.claimed_at)?,
        };
        insert_unique(&mut decoded, "claim task id", claim.task_id.clone(), claim)?;
    }
    Ok(decoded)
}

fn insert_unique<K: Ord + Display, V>(
    map: &mut BTreeMap<K, V>,
    field: &'static str,
    key: K,
    value: V,
) -> Result<(), DecodeReplicaStateError> {
    match map.entry(key) {
        Entry::Vacant(entry) => {
            entry.insert(value);
            Ok(())
        }
        Entry::Occupied(entry) => Err(invalid(
            field,
            format!("{} appears more than once", entry.key()),
        )),
    }
}

fn decode_task_id(field: &'static str, raw: &str) -> Result<TaskId, DecodeReplicaStateError> {
    TaskId::try_new(raw).map_err(|error| invalid(field, error))
}

fn version_message(version: ReplicaVersion) -> pb::ReplicaVersion {
    let (timestamp, origin) = version.into_parts();
    pb::ReplicaVersion {
        timestamp: timestamp.get(),
        origin: origin.map(BoxName::into_inner),
    }
}

fn decode_version(
    version: Option<pb::ReplicaVersion>,
) -> Result<ReplicaVersion, DecodeReplicaStateError> {
    let version = version.ok_or_else(|| invalid("version", "is required"))?;
    if i64::try_from(version.timestamp).is_err() {
        return Err(invalid("version", "timestamp exceeds the supported range"));
    }
    Ok(ReplicaVersion::new(
        HybridTimestamp::new(version.timestamp),
        version
            .origin
            .map(|origin| decode::<BoxName>("version origin", &origin))
            .transpose()?,
    ))
}

fn decode_fold_choice(value: i32) -> Result<Option<FoldChoice>, DecodeReplicaStateError> {
    match pb::TaskFoldChoice::try_from(value) {
        Ok(pb::TaskFoldChoice::Unspecified) => Ok(None),
        Ok(pb::TaskFoldChoice::Followup) => Ok(Some(FoldChoice::Followup)),
        Ok(pb::TaskFoldChoice::Independent) => Ok(Some(FoldChoice::Independent)),
        Err(_) => Err(invalid(
            "task fold choice",
            format!("unknown value {value}"),
        )),
    }
}

fn project_fields_message(project: ProjectReplica) -> pb::ReplicaProjectFields {
    let (source_kind, source_value) = match project.source {
        Some(source) => (
            Some(source.kind().to_string()),
            Some(source.value().as_ref().to_string()),
        ),
        None => (None, None),
    };
    pb::ReplicaProjectFields {
        title: project.title.into_inner(),
        source_kind,
        source_value,
        tasks_kind: project.tasks.kind().to_string(),
        tasks_path: project.tasks.path().as_ref().to_string(),
        obsidian_vault: project.obsidian_vault.map(ObsidianVault::into_inner),
        created_at: project.created_at.into_inner(),
    }
}

fn decode_project_fields(
    fields: pb::ReplicaProjectFields,
) -> Result<ProjectReplica, DecodeReplicaStateError> {
    let source = match (fields.source_kind, fields.source_value) {
        (None, None) => None,
        (Some(kind), Some(value)) => Some(ProjectSource::new(
            ProjectSourceKind::try_from(kind.as_str())
                .map_err(|error| invalid("project source kind", error))?,
            ProjectSourceValue::try_new(value)
                .map_err(|error| invalid("project source value", error))?,
        )),
        _ => {
            return Err(invalid(
                "project source",
                "kind and value must both be present or absent",
            ));
        }
    };
    Ok(ProjectReplica {
        title: ProjectName::try_new(fields.title)
            .map_err(|error| invalid("project title", error))?,
        source,
        tasks: ProjectTasks::new(
            ProjectTasksKind::try_from(fields.tasks_kind.as_str())
                .map_err(|error| invalid("project tasks kind", error))?,
            ProjectTasksPath::try_new(fields.tasks_path)
                .map_err(|error| invalid("project tasks path", error))?,
        ),
        obsidian_vault: fields
            .obsidian_vault
            .map(|vault| {
                ObsidianVault::try_new(vault)
                    .map_err(|error| invalid("project obsidian vault", error))
            })
            .transpose()?,
        created_at: decode::<ProjectCreatedAt>("project created_at", &fields.created_at)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> ReplicaState {
        let version = |timestamp| {
            ReplicaVersion::new(
                HybridTimestamp::new(timestamp),
                Some(BoxName::try_new("desktop").unwrap()),
            )
        };
        let mut entries = ReplicaEntries::default();
        entries.projects.insert(
            "FOO".parse().unwrap(),
            Versioned {
                version: version(7),
                value: Some(ProjectReplica {
                    title: ProjectName::try_new("foo").unwrap(),
                    source: Some(ProjectSource::new(
                        ProjectSourceKind::Directory,
                        ProjectSourceValue::try_new("~/projects/foo").unwrap(),
                    )),
                    tasks: ProjectTasks::new(
                        ProjectTasksKind::Directory,
                        ProjectTasksPath::try_new("~/tasks/foo").unwrap(),
                    ),
                    obsidian_vault: Some("~/tasks".parse().unwrap()),
                    created_at: "2026-10-24T00:00:00.000Z".parse().unwrap(),
                }),
            },
        );
        entries.project_pauses.insert(
            "FOO".parse().unwrap(),
            Versioned {
                version: version(11),
                value: Some(true),
            },
        );
        entries.project_snapshots.insert(
            "OLD".parse().unwrap(),
            Versioned {
                version: version(12),
                value: None,
            },
        );
        entries.project_landings.insert(
            "FOO".parse().unwrap(),
            Versioned {
                version: version(13),
                value: Some(ProjectLanding::Command("just land".parse().unwrap())),
            },
        );
        entries.project_landings.insert(
            "OLD".parse().unwrap(),
            Versioned {
                version: version(14),
                value: None,
            },
        );
        entries.projects.insert(
            "OLD".parse().unwrap(),
            Versioned {
                version: version(8),
                value: None,
            },
        );
        let group = TaskGroupKey {
            project: "FOO".parse().unwrap(),
            name: "docs".parse().unwrap(),
        };
        entries.task_groups.insert(
            group,
            Versioned {
                version: ReplicaVersion::legacy(),
                value: Some(TaskGroupReplica {
                    parent: Some("release".parse().unwrap()),
                }),
            },
        );
        entries.task_group_members.insert(
            "FOO-0001".parse().unwrap(),
            Versioned {
                version: version(9),
                value: Some("docs".parse().unwrap()),
            },
        );
        entries.task_fold_choices.insert(
            "FOO-0002".parse().unwrap(),
            Versioned {
                version: version(10),
                value: None,
            },
        );
        ReplicaState {
            box_name: BoxName::try_new("desktop").unwrap(),
            seed_pending: true,
            entries,
            task_sequences: BTreeMap::from([("FOO".parse().unwrap(), 42)]),
        }
    }

    #[test]
    fn replica_state_round_trips_values_versions_and_removals() {
        let state = state();
        let decoded =
            decode_get_replica_state_response(get_replica_state_response(state.clone())).unwrap();
        assert_eq!(decoded, state);
    }

    #[test]
    fn decoding_rejects_repeated_resources_and_values_outside_their_range() {
        let mut repeated = get_replica_state_response(state());
        repeated.projects.push(repeated.projects[0].clone());
        assert!(decode_get_replica_state_response(repeated).is_err());

        let mut sequence = get_replica_state_response(state());
        sequence.task_sequences[0].last_task_number = 10_000;
        assert!(decode_get_replica_state_response(sequence).is_err());

        let mut unversioned = get_replica_state_response(state());
        unversioned.task_group_members[0].version = None;
        assert!(decode_get_replica_state_response(unversioned).is_err());

        let mut fold = get_replica_state_response(state());
        fold.task_fold_choices[0].choice = 9;
        assert!(decode_get_replica_state_response(fold).is_err());

        let mut landing = get_replica_state_response(state());
        landing.project_landings[0].landing = Some(pb::ProjectLanding { mode: None });
        assert!(decode_get_replica_state_response(landing).is_err());
    }

    fn claims(notice: pb::WatchReplicaChangesResponse) -> pb::ReplicaClaims {
        match notice.event {
            Some(pb::watch_replica_changes_response::Event::Claims(claims)) => Some(claims),
            _ => None,
        }
        .unwrap()
    }

    #[test]
    fn claim_notices_round_trip_and_reject_repeated_tasks() {
        let claim = TaskClaim {
            task_id: TaskId::try_new("FOO-0001").unwrap(),
            claimant: Claimant {
                agent: "claude".parse().unwrap(),
                box_name: Some(BoxName::try_new("gus").unwrap()),
                session_id: Some("3f9c2e".parse().unwrap()),
                conversation_id: Some("7c1e5f2b-0000-4000-8000-000000000001".parse().unwrap()),
            },
            claimed_at: "2026-10-28T12:00:00-03:00".parse().unwrap(),
        };
        let notice = claims(replica_claims_notice(vec![claim.clone()]));
        assert_eq!(
            decode_replica_claims(notice.clone()).unwrap(),
            BTreeMap::from([(claim.task_id.clone(), claim)])
        );

        let mut repeated = notice;
        repeated.claims.push(repeated.claims[0].clone());
        assert!(decode_replica_claims(repeated).is_err());
    }
}
