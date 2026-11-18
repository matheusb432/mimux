use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

use pwf_application::{
    ports::{
        project_store::ProjectStore as _,
        replica_store::ReplicaStore as _,
        task_groups::{TaskGroupChange, TaskGroupStore as _},
    },
    replication::LocalReplica,
};
use pwf_models::{
    change::BoxName,
    project::{
        HomeDirectory, ProjectId, ProjectLanding, ProjectTasks, ProjectTasksKind, ProjectTasksPath,
    },
    replication::{HybridTimestamp, ReplicaVersion},
    task::{FoldChoice, TaskGroupName},
};
use pwf_wire::{
    patch_field::PatchField,
    project::{ProjectFields, ProjectStatusFilter, RenameProject, UpdateProject},
    replication::{ReplicaEntries, ReplicaState, TaskGroupKey, Versioned},
    set_field::SetField,
};

use super::SqliteReplicaStore;
use crate::{database, project_store::SqliteProjectStore, task_group_store::SqliteTaskGroupStore};

const HOME: &str = "/home/someone";

struct Registry {
    _directory: tempfile::TempDir,
    projects: SqliteProjectStore,
    groups: SqliteTaskGroupStore,
    replica: SqliteReplicaStore,
    box_name: BoxName,
}

impl Registry {
    async fn open(box_name: &str) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let pool = database::build_pool(&directory.path().join("pwf.sqlite3"))
            .await
            .unwrap();
        database::migrate_database(&pool).await.unwrap();
        let projects = SqliteProjectStore::new(pool.clone());
        let box_name = BoxName::try_new(box_name).unwrap();
        Self {
            _directory: directory,
            replica: SqliteReplicaStore::new(projects.clone(), home(), Some(box_name.clone())),
            groups: SqliteTaskGroupStore::new(pool),
            projects,
            box_name,
        }
    }

    async fn state(&self, seed_pending: bool) -> ReplicaState {
        let LocalReplica {
            entries,
            task_sequences,
            ..
        } = self.replica.read_replica().await.unwrap();
        ReplicaState {
            box_name: self.box_name.clone(),
            seed_pending,
            entries,
            task_sequences,
        }
    }

    async fn add(&self, raw: &str, tasks_path: &str) {
        self.projects
            .add_project(fields(raw, tasks_path), &home())
            .await
            .unwrap();
    }

    async fn projects(&self) -> Vec<(String, String, String, bool)> {
        self.projects
            .list_projects(ProjectStatusFilter::IncludingPaused)
            .await
            .unwrap()
            .into_iter()
            .map(|project| {
                (
                    project.id.to_string(),
                    project.title.to_string(),
                    project.tasks.path().to_string(),
                    project.is_paused,
                )
            })
            .collect()
    }
}

fn home() -> HomeDirectory {
    HomeDirectory::new(PathBuf::from(HOME))
}

fn id(raw: &str) -> ProjectId {
    raw.parse().unwrap()
}

fn group(raw: &str) -> TaskGroupName {
    raw.parse().unwrap()
}

fn fields(raw: &str, tasks_path: &str) -> ProjectFields {
    ProjectFields {
        id: id(raw),
        title: pwf_models::project::ProjectName::try_new(raw.to_ascii_lowercase()).unwrap(),
        source: None,
        tasks: ProjectTasks::new(
            ProjectTasksKind::Directory,
            ProjectTasksPath::try_new(tasks_path).unwrap(),
        ),
        obsidian_vault: None,
        snapshot_enabled: false,
    }
}

#[tokio::test]
async fn existing_rows_become_legacy_entries_and_later_writes_are_versioned() {
    let registry = Registry::open("gus").await;
    registry.add("FOO", &format!("{HOME}/tasks/foo")).await;

    let baseline = registry.replica.read_replica().await.unwrap();
    let foo = &baseline.entries.projects[&id("FOO")];
    assert!(foo.version.is_legacy());
    assert_eq!(
        foo.value.as_ref().unwrap().tasks.path().as_ref(),
        "~/tasks/foo"
    );

    registry.projects.pause_project(id("FOO")).await.unwrap();
    assert_eq!(registry.replica.record_local_changes().await.unwrap(), 1);
    assert_eq!(registry.replica.record_local_changes().await.unwrap(), 0);
    let paused = registry.replica.read_replica().await.unwrap();
    let pause = &paused.entries.project_pauses[&id("FOO")];
    assert_eq!(pause.value, Some(true));
    assert!(!pause.version.is_legacy());
    assert_eq!(pause.version.origin(), Some(&registry.box_name));
    assert!(paused.entries.projects[&id("FOO")].version.is_legacy());
}

#[tokio::test]
async fn a_local_resume_supersedes_a_pause_observed_from_a_future_clock() {
    let registry = Registry::open("laptop").await;
    registry.add("FOO", "~/db/foo").await;
    let mut peer = registry.state(false).await;
    peer.box_name = BoxName::try_new("desktop").unwrap();
    let paused = peer.entries.project_pauses.get_mut(&id("FOO")).unwrap();
    paused.value = Some(true);
    paused.version =
        ReplicaVersion::new(HybridTimestamp::new(1 << 62), Some(peer.box_name.clone()));
    registry.replica.merge_replica(&peer, false).await.unwrap();

    registry
        .projects
        .resume_project(id("FOO"), &home())
        .await
        .unwrap();
    let local = registry.state(false).await;
    let resumed = &local.entries.project_pauses[&id("FOO")];
    assert_eq!(resumed.value, Some(false));
    assert!(resumed.version > peer.entries.project_pauses[&id("FOO")].version);

    registry.replica.merge_replica(&peer, false).await.unwrap();
    assert!(!registry.projects().await[0].3);
}

#[tokio::test]
async fn a_local_snapshot_setting_supersedes_one_observed_from_a_future_clock() {
    let registry = Registry::open("laptop").await;
    registry.add("FOO", "~/db/foo").await;
    let mut peer = registry.state(false).await;
    peer.box_name = BoxName::try_new("desktop").unwrap();
    let enabled = peer.entries.project_snapshots.get_mut(&id("FOO")).unwrap();
    enabled.value = Some(true);
    enabled.version =
        ReplicaVersion::new(HybridTimestamp::new(1 << 62), Some(peer.box_name.clone()));
    registry.replica.merge_replica(&peer, false).await.unwrap();

    registry
        .projects
        .update_project(UpdateProject {
            id: id("FOO"),
            source: PatchField::NoAction,
            obsidian_vault: PatchField::NoAction,
            snapshot_enabled: SetField::Set(false),
            landing: SetField::NoAction,
        })
        .await
        .unwrap();
    let local = registry.state(false).await;
    let disabled = &local.entries.project_snapshots[&id("FOO")];
    assert_eq!(disabled.value, Some(false));
    assert!(disabled.version > peer.entries.project_snapshots[&id("FOO")].version);

    registry.replica.merge_replica(&peer, false).await.unwrap();
    let project = registry
        .projects
        .get_project(pwf_wire::project::GetProject::new(
            id("FOO"),
            ProjectStatusFilter::IncludingPaused,
        ))
        .await
        .unwrap();
    assert!(!project.snapshot_enabled);
}

#[tokio::test]
async fn metadata_only_merges_record_first_sync_and_observe_future_clocks() {
    let registry = Registry::open("laptop").await;
    let clock = HybridTimestamp::new(1 << 62);
    let mut peer = ReplicaState {
        box_name: BoxName::try_new("desktop").unwrap(),
        seed_pending: false,
        entries: ReplicaEntries::default(),
        task_sequences: BTreeMap::new(),
    };
    let removed = Versioned {
        version: ReplicaVersion::new(clock, Some(peer.box_name.clone())),
        value: None,
    };
    peer.entries
        .project_pauses
        .insert(id("GONE"), removed.clone());
    peer.entries.project_snapshots.insert(id("GONE"), removed);

    let outcome = registry.replica.merge_replica(&peer, false).await.unwrap();
    assert_eq!(outcome.adopted, 2);
    assert!(outcome.first_sync);
    assert!(!outcome.registry_changed);
    let local = registry.replica.read_replica().await.unwrap();
    assert!(local.first_synced_peers.contains(&peer.box_name));
    assert_eq!(local.entries, peer.entries);

    registry.add("FOO", "~/db/foo").await;
    let local = registry.replica.read_replica().await.unwrap();
    assert!(local.entries.projects[&id("FOO")].version.timestamp() > clock);
    assert_eq!(registry.replica.record_local_changes().await.unwrap(), 0);
}

#[tokio::test]
async fn materialized_setting_tombstones_are_versioned_before_merge_returns() {
    let registry = Registry::open("laptop").await;
    registry.add("FOO", "~/db/foo").await;
    let mut peer = registry.state(false).await;
    peer.box_name = BoxName::try_new("desktop").unwrap();
    let clock = HybridTimestamp::new(1 << 62);
    let removed = Versioned {
        version: ReplicaVersion::new(clock, Some(peer.box_name.clone())),
        value: None,
    };
    peer.entries
        .project_pauses
        .insert(id("FOO"), removed.clone());
    peer.entries.project_snapshots.insert(id("FOO"), removed);

    let outcome = registry.replica.merge_replica(&peer, false).await.unwrap();
    assert!(outcome.registry_changed);
    assert_eq!(registry.replica.record_local_changes().await.unwrap(), 0);
    let local = registry.replica.read_replica().await.unwrap();
    for entry in [
        &local.entries.project_pauses[&id("FOO")],
        &local.entries.project_snapshots[&id("FOO")],
    ] {
        assert_eq!(entry.value, Some(false));
        assert!(entry.version.timestamp() > clock);
        assert_eq!(entry.version.origin(), Some(&registry.box_name));
    }
}

#[tokio::test]
async fn materialized_group_repairs_are_versioned_before_merge_returns() {
    let desktop = Registry::open("desktop").await;
    desktop.add("FOO", "~/db/foo").await;
    let laptop = Registry::open("laptop").await;
    laptop
        .replica
        .merge_replica(&desktop.state(false).await, false)
        .await
        .unwrap();
    desktop
        .groups
        .apply_task_group_changes(
            &id("FOO"),
            &[
                TaskGroupChange::Create {
                    name: group("alpha"),
                    parent: None,
                },
                TaskGroupChange::Create {
                    name: group("beta"),
                    parent: Some(group("alpha")),
                },
                TaskGroupChange::Reparent {
                    name: group("alpha"),
                    parent: Some(group("beta")),
                },
            ],
        )
        .await
        .unwrap();
    let peer = desktop.state(false).await;
    let outcome = laptop.replica.merge_replica(&peer, false).await.unwrap();
    assert!(outcome.registry_changed);
    assert_eq!(outcome.repairs, 1);
    assert_eq!(laptop.replica.record_local_changes().await.unwrap(), 0);
    let local = laptop.replica.read_replica().await.unwrap();
    let key = TaskGroupKey {
        project: id("FOO"),
        name: group("alpha"),
    };
    let repaired = &local.entries.task_groups[&key];
    assert_eq!(repaired.value.as_ref().unwrap().parent, None);
    assert_eq!(repaired.version.origin(), Some(&laptop.box_name));
    assert!(repaired.version > peer.entries.task_groups[&key].version);
}

#[tokio::test]
async fn a_seeded_box_converges_on_the_seed_registry_and_keeps_its_own_writes() {
    let desktop = Registry::open("desktop").await;
    desktop.add("FOO", "~/db/foo").await;
    desktop.add("BAR", "~/db/bar").await;
    desktop
        .groups
        .apply_task_group_changes(
            &id("FOO"),
            &[
                TaskGroupChange::Create {
                    name: group("release"),
                    parent: None,
                },
                TaskGroupChange::Create {
                    name: group("docs"),
                    parent: Some(group("release")),
                },
                TaskGroupChange::Assign {
                    task: "FOO-0003".parse().unwrap(),
                    group: Some(group("docs")),
                },
                TaskGroupChange::ChooseFold {
                    task: "FOO-0004".parse().unwrap(),
                    choice: Some(FoldChoice::Independent),
                },
            ],
        )
        .await
        .unwrap();
    desktop
        .projects
        .advance_task_sequence(&id("FOO"), Some(&"FOO-0007".parse().unwrap()))
        .await
        .unwrap();
    let gus = Registry::open("gus").await;
    gus.add("FOO", "~/old/foo").await;
    gus.add("GONE", "~/old/gone").await;
    gus.projects
        .advance_task_sequence(&id("FOO"), Some(&"FOO-0009".parse().unwrap()))
        .await
        .unwrap();
    gus.replica.record_local_changes().await.unwrap();
    // A write after the upgrade, while the desktop was away.
    gus.add("NEW", "~/db/new").await;

    let outcome = gus
        .replica
        .merge_replica(&desktop.state(false).await, true)
        .await
        .unwrap();
    assert!(outcome.seeded && outcome.first_sync && outcome.registry_changed);
    desktop
        .replica
        .merge_replica(&gus.state(false).await, false)
        .await
        .unwrap();

    let expected = vec![
        ("BAR".into(), "bar".into(), "~/db/bar".into(), false),
        ("FOO".into(), "foo".into(), "~/db/foo".into(), false),
        ("NEW".into(), "new".into(), "~/db/new".into(), false),
    ];
    assert_eq!(gus.projects().await, expected);
    assert_eq!(desktop.projects().await, expected);
    let ids = BTreeSet::from([id("FOO")]);
    for registry in [&desktop, &gus] {
        let grouping = registry.groups.read_task_grouping(&ids).await.unwrap();
        let foo = &grouping[&id("FOO")];
        assert_eq!(foo.groups.len(), 2);
        assert_eq!(foo.members, [("FOO-0003".parse().unwrap(), group("docs"))]);
        assert_eq!(
            foo.fold_choices,
            [("FOO-0004".parse().unwrap(), FoldChoice::Independent)]
        );
        let local = registry.replica.read_replica().await.unwrap();
        assert_eq!(local.task_sequences[&id("FOO")], 9);
    }
    assert_eq!(
        gus.replica.read_replica().await.unwrap().entries,
        desktop.replica.read_replica().await.unwrap().entries
    );
    let repeated = gus
        .replica
        .merge_replica(&desktop.state(false).await, true)
        .await
        .unwrap();
    assert_eq!((repeated.adopted, repeated.dropped), (0, 0));
    assert!(!repeated.seeded && !repeated.registry_changed);
}

#[tokio::test]
async fn project_id_renames_and_group_removals_replicate_as_tombstones() {
    let desktop = Registry::open("desktop").await;
    desktop.add("FOO", "~/db/foo").await;
    desktop
        .groups
        .apply_task_group_changes(
            &id("FOO"),
            &[
                TaskGroupChange::Create {
                    name: group("docs"),
                    parent: None,
                },
                TaskGroupChange::Create {
                    name: group("old"),
                    parent: None,
                },
            ],
        )
        .await
        .unwrap();
    let laptop = Registry::open("laptop").await;
    laptop
        .replica
        .merge_replica(&desktop.state(false).await, false)
        .await
        .unwrap();

    let foo = desktop
        .projects
        .get_project(pwf_wire::project::GetProject::new(
            id("FOO"),
            ProjectStatusFilter::IncludingPaused,
        ))
        .await
        .unwrap();
    desktop
        .projects
        .rename_project(
            RenameProject {
                current_id: id("FOO"),
                fields: fields("BAR", "~/db/bar"),
            },
            &foo,
            &home(),
        )
        .await
        .unwrap();
    desktop
        .groups
        .apply_task_group_changes(
            &id("BAR"),
            &[TaskGroupChange::Remove { name: group("old") }],
        )
        .await
        .unwrap();
    laptop
        .replica
        .merge_replica(&desktop.state(false).await, false)
        .await
        .unwrap();

    assert_eq!(
        laptop.projects().await,
        [("BAR".into(), "bar".into(), "~/db/bar".into(), false)]
    );
    let grouping = laptop
        .groups
        .read_task_grouping(&BTreeSet::from([id("BAR")]))
        .await
        .unwrap();
    assert_eq!(
        grouping[&id("BAR")]
            .groups
            .iter()
            .map(|record| record.name.to_string())
            .collect::<Vec<_>>(),
        ["docs"]
    );
    let entries = laptop.replica.read_replica().await.unwrap().entries;
    assert_eq!(entries.projects[&id("FOO")].value, None);
    assert_eq!(laptop.replica.record_local_changes().await.unwrap(), 0);
}

#[tokio::test]
async fn landings_replicate_and_off_is_recorded_only_as_the_removal_of_a_choice() {
    let tower = Registry::open("tower").await;
    let gus = Registry::open("gus").await;
    for registry in [&tower, &gus] {
        registry.add("FOO", "~/db/foo").await;
        let state = registry.state(false).await;
        assert!(state.entries.project_landings.is_empty());
    }
    let set_landing = async |registry: &Registry, landing| {
        registry
            .projects
            .update_project(UpdateProject {
                id: id("FOO"),
                source: PatchField::NoAction,
                obsidian_vault: PatchField::NoAction,
                snapshot_enabled: SetField::NoAction,
                landing: SetField::Set(landing),
            })
            .await
            .unwrap();
    };
    let landing = async |registry: &Registry| {
        registry
            .projects
            .get_project(pwf_wire::project::GetProject::new(
                id("FOO"),
                ProjectStatusFilter::IncludingPaused,
            ))
            .await
            .unwrap()
            .landing
    };
    let command = ProjectLanding::Command("just land".parse().unwrap());
    set_landing(&tower, command.clone()).await;

    let outcome = gus
        .replica
        .merge_replica(&tower.state(false).await, false)
        .await
        .unwrap();
    assert!(outcome.registry_changed);
    assert_eq!(landing(&gus).await, command);
    assert_eq!(gus.replica.record_local_changes().await.unwrap(), 0);

    set_landing(&gus, ProjectLanding::Off).await;
    let gus_state = gus.state(false).await;
    let removal = &gus_state.entries.project_landings[&id("FOO")];
    assert_eq!(removal.value, None);
    assert_eq!(removal.version.origin(), Some(&gus.box_name));
    tower
        .replica
        .merge_replica(&gus_state, false)
        .await
        .unwrap();
    assert_eq!(landing(&tower).await, ProjectLanding::Off);
}
