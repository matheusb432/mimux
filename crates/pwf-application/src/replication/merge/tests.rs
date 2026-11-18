use std::collections::BTreeMap;

use pwf_models::{
    change::BoxName,
    project::{
        ProjectCreatedAt, ProjectId, ProjectLanding, ProjectName, ProjectTasks, ProjectTasksKind,
        ProjectTasksPath,
    },
    replication::{HybridTimestamp, ReplicaVersion},
    task::{FoldChoice, TaskGroupName, TaskId},
};
use pwf_wire::replication::{
    ProjectReplica, ReplicaEntries, ReplicaState, TaskGroupKey, TaskGroupReplica, Versioned,
};

use super::{MergePlan, ProjectCollision, plan};

fn id(raw: &str) -> ProjectId {
    raw.parse().unwrap()
}

fn task(raw: &str) -> TaskId {
    raw.parse().unwrap()
}

fn group(raw: &str) -> TaskGroupName {
    raw.parse().unwrap()
}

fn written(timestamp: u64, origin: &str) -> ReplicaVersion {
    ReplicaVersion::new(
        HybridTimestamp::new(timestamp),
        Some(BoxName::try_new(origin).unwrap()),
    )
}

fn project(title: &str, path: &str) -> ProjectReplica {
    ProjectReplica {
        title: ProjectName::try_new(title).unwrap(),
        source: None,
        tasks: ProjectTasks::new(
            ProjectTasksKind::Directory,
            ProjectTasksPath::try_new(path).unwrap(),
        ),
        obsidian_vault: None,
        created_at: "2026-10-01T00:00:00.000Z"
            .parse::<ProjectCreatedAt>()
            .unwrap(),
    }
}

fn entry<V>(version: ReplicaVersion, value: Option<V>) -> Versioned<V> {
    Versioned { version, value }
}

/// One box's entries and counters, updated the way the registry applies a plan.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Replica {
    entries: ReplicaEntries,
    task_sequences: BTreeMap<ProjectId, u16>,
}

impl Replica {
    fn with_project(mut self, raw: &str, version: ReplicaVersion, value: ProjectReplica) -> Self {
        self.entries
            .projects
            .insert(id(raw), entry(version, Some(value)));
        self
    }

    fn state(&self, box_name: &str, seed_pending: bool) -> ReplicaState {
        ReplicaState {
            box_name: BoxName::try_new(box_name).unwrap(),
            seed_pending,
            entries: self.entries.clone(),
            task_sequences: self.task_sequences.clone(),
        }
    }

    fn pull(&mut self, peer: &ReplicaState, seeding: bool) -> MergePlan {
        let plan = plan(&self.entries, &self.task_sequences, peer, seeding);
        let adopted = plan.adopted.clone();
        let entries = &mut self.entries;
        entries.projects.extend(adopted.projects);
        entries.project_pauses.extend(adopted.project_pauses);
        entries.project_snapshots.extend(adopted.project_snapshots);
        entries.project_landings.extend(adopted.project_landings);
        entries.task_groups.extend(adopted.task_groups);
        entries
            .task_group_members
            .extend(adopted.task_group_members);
        entries.task_fold_choices.extend(adopted.task_fold_choices);
        let dropped = &plan.dropped;
        entries
            .projects
            .retain(|key, _| !dropped.projects.contains(key));
        entries
            .project_pauses
            .retain(|key, _| !dropped.project_pauses.contains(key));
        entries
            .project_snapshots
            .retain(|key, _| !dropped.project_snapshots.contains(key));
        entries
            .project_landings
            .retain(|key, _| !dropped.project_landings.contains(key));
        entries
            .task_groups
            .retain(|key, _| !dropped.task_groups.contains(key));
        entries
            .task_group_members
            .retain(|key, _| !dropped.task_group_members.contains(key));
        entries
            .task_fold_choices
            .retain(|key, _| !dropped.task_fold_choices.contains(key));
        self.task_sequences.extend(plan.task_sequences.clone());
        plan
    }
}

#[test]
fn later_writes_win_and_identical_versions_keep_the_greater_value() {
    let mut local =
        Replica::default().with_project("FOO", written(1, "gus"), project("foo", "~/foo"));
    let folds = &mut local.entries.task_fold_choices;
    folds.insert(
        task("FOO-0001"),
        entry(written(10, "gus"), Some(FoldChoice::Followup)),
    );
    folds.insert(
        task("FOO-0002"),
        entry(written(30, "gus"), Some(FoldChoice::Followup)),
    );
    folds.insert(
        task("FOO-0003"),
        entry(ReplicaVersion::legacy(), Some(FoldChoice::Followup)),
    );
    let mut remote = Replica::default();
    let folds = &mut remote.entries.task_fold_choices;
    folds.insert(task("FOO-0001"), entry(written(20, "desktop"), None));
    folds.insert(
        task("FOO-0002"),
        entry(written(20, "desktop"), Some(FoldChoice::Independent)),
    );
    folds.insert(
        task("FOO-0003"),
        entry(ReplicaVersion::legacy(), Some(FoldChoice::Independent)),
    );

    let plan = local.pull(&remote.state("desktop", false), false);

    assert_eq!(
        plan.adopted.task_fold_choices.keys().collect::<Vec<_>>(),
        [&task("FOO-0001"), &task("FOO-0003")]
    );
    assert_eq!(
        local.entries.task_fold_choices[&task("FOO-0003")].value,
        Some(FoldChoice::Independent)
    );
    assert_eq!(plan.groupings.keys().collect::<Vec<_>>(), [&id("FOO")]);
}

#[test]
fn a_peer_landing_is_written_to_its_project_and_its_removal_turns_landing_off() {
    let mut local =
        Replica::default().with_project("FOO", written(1, "gus"), project("foo", "~/foo"));
    let mut remote = local.clone();
    let command = ProjectLanding::Command("just land".parse().unwrap());
    remote
        .entries
        .project_landings
        .insert(id("FOO"), entry(written(5, "tower"), Some(command.clone())));

    let plan = local.pull(&remote.state("tower", false), false);
    let planned = plan.projects[&id("FOO")].as_ref().unwrap();
    assert_eq!(planned.landing, command);

    remote
        .entries
        .project_landings
        .insert(id("FOO"), entry(written(9, "tower"), None));
    let plan = local.pull(&remote.state("tower", false), false);
    let planned = plan.projects[&id("FOO")].as_ref().unwrap();
    assert_eq!(planned.landing, ProjectLanding::Off);
    assert!(
        local
            .pull(&remote.state("tower", false), false)
            .projects
            .is_empty()
    );
}

#[test]
fn merges_converge_whichever_box_pulls_first_and_repeat_as_no_ops() {
    let mut desktop = Replica::default().with_project(
        "FOO",
        written(5, "desktop"),
        project("foo", "~/tasks/foo"),
    );
    desktop
        .entries
        .project_pauses
        .insert(id("FOO"), entry(written(5, "desktop"), Some(false)));
    desktop
        .entries
        .projects
        .insert(id("OLD"), entry(written(9, "desktop"), None));
    desktop.task_sequences.insert(id("FOO"), 12);
    let mut gus = Replica::default()
        .with_project("FOO", written(4, "gus"), project("foo", "~/old/foo"))
        .with_project("OLD", written(3, "gus"), project("old", "~/tasks/old"));
    gus.entries
        .project_pauses
        .insert(id("FOO"), entry(written(7, "gus"), Some(true)));
    gus.task_sequences.insert(id("FOO"), 15);

    let mut desktop_first = (desktop.clone(), gus.clone());
    desktop_first
        .0
        .pull(&desktop_first.1.state("gus", false), false);
    desktop_first
        .1
        .pull(&desktop_first.0.state("desktop", false), false);
    let mut gus_first = (desktop, gus);
    gus_first
        .1
        .pull(&gus_first.0.state("desktop", false), false);
    gus_first.0.pull(&gus_first.1.state("gus", false), false);

    assert_eq!(desktop_first.0, desktop_first.1);
    assert_eq!(desktop_first, gus_first);
    let merged = &desktop_first.0;
    let foo = merged.entries.projects[&id("FOO")].value.as_ref().unwrap();
    assert_eq!(foo.tasks.path().as_ref(), "~/tasks/foo");
    assert_eq!(merged.entries.project_pauses[&id("FOO")].value, Some(true));
    assert_eq!(merged.entries.projects[&id("OLD")].value, None);
    assert_eq!(merged.task_sequences[&id("FOO")], 15);
    let again = desktop_first
        .0
        .clone()
        .pull(&desktop_first.1.state("gus", false), false);
    assert!(again.adopted.is_empty() && again.task_sequences.is_empty());
}

#[test]
fn the_first_sync_from_a_seed_replaces_legacy_rows_and_keeps_newer_writes() {
    let legacy = ReplicaVersion::legacy();
    let mut desktop = Replica::default()
        .with_project("FOO", legacy.clone(), project("foo", "~/projects/db/foo"))
        .with_project("BAR", legacy.clone(), project("bar", "~/projects/db/bar"));
    let mut gus = Replica::default()
        .with_project("FOO", legacy.clone(), project("foo", "~/old/foo"))
        .with_project("BAR", legacy.clone(), project("bar", "~/old/bar"))
        .with_project("GONE", legacy.clone(), project("gone", "~/old/gone"))
        .with_project("NEW", written(41, "gus"), project("new", "~/projects/db/new"));
    // Pausing a legacy project after the upgrade keeps the seed's copy of its other fields.
    gus.entries
        .project_pauses
        .insert(id("BAR"), entry(written(40, "gus"), Some(true)));

    // The desktop ignores the gus's legacy rows while its seed is pending.
    let ignored = desktop.clone().pull(&gus.state("gus", true), false);
    assert_eq!(
        ignored.adopted.projects.keys().collect::<Vec<_>>(),
        [&id("NEW")]
    );
    assert_eq!(
        ignored.adopted.project_pauses.keys().collect::<Vec<_>>(),
        [&id("BAR")]
    );

    let seed = gus.pull(&desktop.state("desktop", false), true);
    assert_eq!(
        seed.dropped.projects.iter().collect::<Vec<_>>(),
        [&id("GONE")]
    );
    assert_eq!(seed.projects[&id("GONE")], None);
    let bar = seed.projects[&id("BAR")].as_ref().unwrap();
    assert_eq!(bar.fields.tasks.path().as_ref(), "~/projects/db/bar");
    assert!(bar.paused);

    desktop.pull(&gus.state("gus", false), false);
    assert_eq!(desktop, gus);
    let foo = desktop.entries.projects[&id("FOO")].value.clone().unwrap();
    assert_eq!(foo.tasks.path().as_ref(), "~/projects/db/foo");
    assert!(desktop.entries.projects.contains_key(&id("NEW")));
}

#[test]
fn a_peer_project_sharing_a_title_or_directory_is_left_out_with_its_settings() {
    let mut local =
        Replica::default().with_project("FOO", written(5, "gus"), project("Shared", "~/tasks/foo"));
    let mut remote = Replica::default()
        .with_project(
            "BAR",
            written(6, "desktop"),
            project("shared", "~/tasks/bar"),
        )
        .with_project("BAZ", written(7, "desktop"), project("baz", "~/tasks/foo"));
    remote.entries.task_groups.insert(
        TaskGroupKey {
            project: id("BAR"),
            name: group("docs"),
        },
        entry(
            written(6, "desktop"),
            Some(TaskGroupReplica { parent: None }),
        ),
    );
    remote
        .entries
        .project_pauses
        .insert(id("BAR"), entry(written(6, "desktop"), Some(true)));

    let plan = local.pull(&remote.state("desktop", false), false);

    let rejected = plan
        .rejected_projects
        .iter()
        .map(|rejection| (rejection.id.to_string(), rejection.collision.clone()))
        .collect::<Vec<_>>();
    assert_eq!(
        rejected,
        [
            (
                "BAR".to_string(),
                ProjectCollision::Title { other: id("FOO") }
            ),
            (
                "BAZ".to_string(),
                ProjectCollision::TasksPath { other: id("FOO") }
            ),
        ]
    );
    assert!(plan.adopted.is_empty());
    assert!(plan.projects.is_empty() && plan.groupings.is_empty());
}

#[test]
fn groupings_are_rebuilt_from_merged_entries_and_repaired() {
    let key = |name: &str| TaskGroupKey {
        project: id("FOO"),
        name: group(name),
    };
    let mut local =
        Replica::default().with_project("FOO", written(1, "gus"), project("foo", "~/tasks/foo"));
    local.entries.task_groups.insert(
        key("alpha"),
        entry(
            written(2, "gus"),
            Some(TaskGroupReplica {
                parent: Some(group("beta")),
            }),
        ),
    );
    local.entries.task_groups.insert(
        key("beta"),
        entry(written(2, "gus"), Some(TaskGroupReplica { parent: None })),
    );
    let mut remote = local.clone();
    remote.entries.task_groups.insert(
        key("beta"),
        entry(
            written(3, "desktop"),
            Some(TaskGroupReplica {
                parent: Some(group("alpha")),
            }),
        ),
    );
    let members = &mut remote.entries.task_group_members;
    members.insert(
        task("FOO-0001"),
        entry(written(3, "desktop"), Some(group("removed"))),
    );
    members.insert(
        task("FOO-0002"),
        entry(written(3, "desktop"), Some(group("beta"))),
    );

    let plan = local.pull(&remote.state("desktop", false), false);

    let grouping = &plan.groupings[&id("FOO")];
    assert_eq!(plan.repairs, 2);
    assert_eq!(
        grouping
            .groups
            .iter()
            .map(|record| (record.name.to_string(), record.parent.clone()))
            .collect::<Vec<_>>(),
        [
            ("alpha".to_string(), None),
            ("beta".to_string(), Some(group("alpha"))),
        ]
    );
    assert_eq!(grouping.members, [(task("FOO-0002"), group("beta"))]);
    assert!(plan.projects.is_empty());
}
