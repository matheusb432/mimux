//! Versions registry writes by comparing the registry's current values with the entries it last
//! recorded: each difference becomes one write by this box, and each recorded resource that no
//! longer exists becomes a tombstone.

use std::collections::BTreeMap;

use pwf_models::{
    change::BoxName,
    replication::{HybridTimestamp, ReplicaVersion},
};
use pwf_wire::replication::{ReplicaEntries, ReplicaValues, Versioned};

/// New entries to record, and the clock reading after the last of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalChanges {
    pub entries: ReplicaEntries,
    pub clock: HybridTimestamp,
}

/// How [`record`] versions the differences it finds.
#[derive(Debug, Clone, Copy)]
pub struct VersionSource<'origin> {
    /// The last clock reading this box recorded or observed.
    pub clock: HybridTimestamp,
    pub wall_ms: u64,
    /// The writing box; standalone boxes write without a name.
    pub origin: Option<&'origin BoxName>,
    /// Versions every current value as legacy instead: a registry that predates replication
    /// records its existing rows this way once, so that a seed peer's rows replace them.
    pub baseline: bool,
}

impl VersionSource<'_> {
    fn next(&mut self) -> ReplicaVersion {
        if self.baseline {
            return ReplicaVersion::legacy();
        }
        self.clock = self.clock.next(self.wall_ms);
        ReplicaVersion::new(self.clock, self.origin.cloned())
    }
}

#[must_use]
pub fn record(
    values: &ReplicaValues,
    entries: &ReplicaEntries,
    mut source: VersionSource<'_>,
) -> LocalChanges {
    let entries = ReplicaEntries {
        projects: differences(&values.projects, &entries.projects, &mut source),
        project_pauses: differences(&values.project_pauses, &entries.project_pauses, &mut source),
        project_snapshots: differences(
            &values.project_snapshots,
            &entries.project_snapshots,
            &mut source,
        ),
        project_landings: differences(
            &values.project_landings,
            &entries.project_landings,
            &mut source,
        ),
        task_groups: differences(&values.task_groups, &entries.task_groups, &mut source),
        task_group_members: differences(
            &values.task_group_members,
            &entries.task_group_members,
            &mut source,
        ),
        task_fold_choices: differences(
            &values.task_fold_choices,
            &entries.task_fold_choices,
            &mut source,
        ),
    };
    LocalChanges {
        entries,
        clock: source.clock,
    }
}

fn differences<K: Ord + Clone, V: PartialEq + Clone>(
    values: &BTreeMap<K, V>,
    entries: &BTreeMap<K, Versioned<V>>,
    source: &mut VersionSource<'_>,
) -> BTreeMap<K, Versioned<V>> {
    let mut changes = BTreeMap::new();
    for (key, value) in values {
        let recorded = entries.get(key).and_then(|entry| entry.value.as_ref());
        if recorded != Some(value) {
            changes.insert(
                key.clone(),
                Versioned {
                    version: source.next(),
                    value: Some(value.clone()),
                },
            );
        }
    }
    for (key, entry) in entries {
        if entry.value.is_some() && !values.contains_key(key) {
            changes.insert(
                key.clone(),
                Versioned {
                    version: source.next(),
                    value: None,
                },
            );
        }
    }
    changes
}

#[cfg(test)]
mod tests {
    use pwf_models::task::{FoldChoice, TaskId};

    use super::*;

    fn task(raw: &str) -> TaskId {
        raw.parse().unwrap()
    }

    fn source(origin: &BoxName, baseline: bool) -> VersionSource<'_> {
        VersionSource {
            clock: HybridTimestamp::new(5 << 16),
            wall_ms: 4,
            origin: Some(origin),
            baseline,
        }
    }

    #[test]
    fn differences_become_versioned_writes_and_missing_resources_become_tombstones() {
        let origin = BoxName::try_new("gus").unwrap();
        let mut values = ReplicaValues::default();
        values
            .task_fold_choices
            .insert(task("FOO-0001"), FoldChoice::Followup);
        values
            .task_fold_choices
            .insert(task("FOO-0002"), FoldChoice::Independent);
        let mut entries = ReplicaEntries::default();
        let recorded = |value| Versioned {
            version: ReplicaVersion::legacy(),
            value,
        };
        entries
            .task_fold_choices
            .insert(task("FOO-0001"), recorded(Some(FoldChoice::Followup)));
        entries
            .task_fold_choices
            .insert(task("FOO-0003"), recorded(Some(FoldChoice::Followup)));
        entries
            .task_fold_choices
            .insert(task("FOO-0004"), recorded(None));

        let changes = record(&values, &entries, source(&origin, false));

        let versions = changes
            .entries
            .task_fold_choices
            .iter()
            .map(|(task, entry)| {
                (
                    task.to_string(),
                    entry.version.timestamp().get(),
                    entry.value,
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(
            versions,
            [
                (
                    "FOO-0002".to_string(),
                    (5 << 16) + 1,
                    Some(FoldChoice::Independent)
                ),
                ("FOO-0003".to_string(), (5 << 16) + 2, None),
            ]
        );
        assert_eq!(changes.clock.get(), (5 << 16) + 2);
        assert!(
            changes
                .entries
                .task_fold_choices
                .values()
                .all(|entry| entry.version.origin() == Some(&origin))
        );
        assert!(
            record(
                &values,
                &changes_applied(&entries, &changes),
                source(&origin, false)
            )
            .entries
            .is_empty()
        );
    }

    #[test]
    fn a_baseline_records_existing_values_as_legacy_rows() {
        let origin = BoxName::try_new("gus").unwrap();
        let mut values = ReplicaValues::default();
        values
            .task_fold_choices
            .insert(task("FOO-0001"), FoldChoice::Followup);

        let changes = record(&values, &ReplicaEntries::default(), source(&origin, true));

        assert!(
            changes
                .entries
                .task_fold_choices
                .values()
                .all(|entry| entry.version.is_legacy())
        );
        assert_eq!(changes.clock.get(), 5 << 16);
    }

    fn changes_applied(entries: &ReplicaEntries, changes: &LocalChanges) -> ReplicaEntries {
        let mut applied = entries.clone();
        applied
            .task_fold_choices
            .extend(changes.entries.task_fold_choices.clone());
        applied
    }
}
