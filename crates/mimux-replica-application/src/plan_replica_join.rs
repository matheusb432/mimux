use std::collections::{BTreeMap, HashMap, HashSet};

use mimux_replica_models::{
    RecordEnvelope, RecordKey, RecordKindMerge, RecordKindName, RecordName,
};

use crate::{
    kind_order::KindOrder,
    ports::{JoinKindReport, RecordKeyRename, RecordKinds},
};

#[derive(Clone, Copy, Debug)]
pub struct PlanReplicaJoin<'records> {
    /// Every record of the box whose workspace the other takes.
    pub source: &'records [RecordEnvelope],
    /// Every record of the box that becomes the source's copy.
    pub copy: &'records [RecordEnvelope],
}

/// What making the copy's records the source's does.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ReplicaJoinPlan {
    /// The copy's records that take the key the source holds them under.
    pub renames: Vec<RecordKeyRename>,
    /// The copy's records the source lacks under any key, which the copy deletes.
    pub deletions: Vec<RecordName>,
    /// The copy's records of union kinds the source lacks, which the source takes.
    pub union_records: Vec<RecordEnvelope>,
    /// What the copy loses and keeps, by kind.
    pub report: BTreeMap<RecordKindName, JoinKindReport>,
}

/// Plans a join from both boxes' records: the module matches the copy's records to the source's
/// by what names them; then by each kind's merge rule the copy deletes what the source lacks of a
/// replaced kind, keeps what it holds of a fixed kind, and both keep a union kind's records, which
/// the source takes. Records of kinds this build does not register take no part.
#[cqrsy::query]
pub fn execute<K: RecordKinds>(
    query: PlanReplicaJoin<'_>,
    kinds: &K,
) -> anyhow::Result<ReplicaJoinPlan> {
    let order = KindOrder::new(kinds.kinds());
    let matched = kinds.match_join(query.source, query.copy)?;
    let renamed: HashMap<(&RecordKindName, &RecordKey), &RecordKey> = matched
        .renames
        .iter()
        .map(|rename| ((&rename.kind, &rename.held), &rename.taken))
        .collect();
    let source_live: HashSet<&RecordName> = query
        .source
        .iter()
        .filter(|record| record.value.is_some())
        .map(|record| &record.name)
        .collect();
    let replaced: HashSet<&RecordName> = matched.replaced.values().flatten().collect();
    let quiet: HashSet<&RecordName> = matched.quiet_deletions.iter().collect();
    let mut plan = ReplicaJoinPlan {
        renames: matched.renames.clone(),
        ..ReplicaJoinPlan::default()
    };
    for record in query.copy.iter().filter(|record| record.value.is_some()) {
        let Some(merge) = order.merge(&record.name.kind) else {
            continue;
        };
        let name = &record.name;
        let translated = RecordName {
            kind: name.kind.clone(),
            key: renamed
                .get(&(&name.kind, &name.key))
                .map_or_else(|| name.key.clone(), |taken| (*taken).clone()),
        };
        let label = matched
            .labels
            .get(name)
            .cloned()
            .unwrap_or_else(|| name.to_string());
        let lost = matched.losses.get(name).map_or(&[][..], Vec::as_slice);
        if source_live.contains(&translated) {
            if replaced.contains(name) {
                kind_report(&mut plan.report, &name.kind)
                    .replaced
                    .push(with_lost(label, lost));
            }
            continue;
        }
        match merge {
            RecordKindMerge::Union => {
                plan.union_records.push(record.clone());
                kind_report(&mut plan.report, &name.kind).kept.push(label);
            }
            RecordKindMerge::Replaced => {
                plan.deletions.push(name.clone());
                if !lost.is_empty() || !quiet.contains(name) {
                    kind_report(&mut plan.report, &name.kind)
                        .deleted
                        .push(with_lost(label, lost));
                }
            }
            RecordKindMerge::Fixed => {}
        }
    }
    Ok(plan)
}

fn kind_report<'report>(
    report: &'report mut BTreeMap<RecordKindName, JoinKindReport>,
    kind: &RecordKindName,
) -> &'report mut JoinKindReport {
    report.entry(kind.clone()).or_default()
}

fn with_lost(label: String, lost: &[String]) -> String {
    if lost.is_empty() {
        label
    } else {
        format!("{label}, losing {}", lost.join(", "))
    }
}

#[cfg(test)]
mod tests {
    use mimux_replica_models::{
        EncodedRecordValue, MachineName, RecordKindSpec, ReplicaHlc, ReplicaSyncRevision,
        ReplicaVersion,
    };

    use super::*;
    use crate::{plan_replica_join, ports::ModuleJoinMatch};

    struct Kinds {
        specs: Vec<RecordKindSpec>,
        matched: ModuleJoinMatch,
    }

    impl RecordKinds for Kinds {
        type Applied = ();

        fn kinds(&self) -> &[RecordKindSpec] {
            &self.specs
        }

        fn match_join(
            &self,
            _source: &[RecordEnvelope],
            _copy: &[RecordEnvelope],
        ) -> anyhow::Result<ModuleJoinMatch> {
            Ok(self.matched.clone())
        }
    }

    fn name(kind: &str, key: &str) -> RecordName {
        RecordName::try_from_parts(format!("test.{kind}"), key.to_owned()).unwrap()
    }

    fn live(kind: &str, key: &str) -> RecordEnvelope {
        RecordEnvelope {
            name: name(kind, key),
            version: ReplicaVersion {
                hlc: ReplicaHlc::new(1),
                machine: MachineName::try_new("tower".to_owned()).unwrap(),
            },
            sync_rev: ReplicaSyncRevision::new(1),
            value: Some(EncodedRecordValue::new(key.as_bytes().to_vec())),
        }
    }

    fn kinds(matched: ModuleJoinMatch) -> Kinds {
        let spec = |kind: &str, merge| RecordKindSpec {
            name: RecordKindName::try_new(format!("test.{kind}")).unwrap(),
            merge,
        };
        Kinds {
            specs: vec![
                spec("layout", RecordKindMerge::Replaced),
                spec("settings", RecordKindMerge::Fixed),
                spec("device", RecordKindMerge::Union),
                spec("tabs", RecordKindMerge::Replaced),
            ],
            matched,
        }
    }

    #[test]
    fn the_copy_deletes_replaced_kinds_keeps_fixed_ones_and_both_keep_union_kinds() {
        let source = [
            live("layout", "a"),
            live("settings", ""),
            live("device", "phone"),
        ];
        let copy = [
            live("layout", "a"),
            live("layout", "b"),
            live("settings", ""),
            live("device", "tablet"),
            live("other", "x"),
        ];
        let plan = plan_replica_join::execute(
            PlanReplicaJoin {
                source: &source,
                copy: &copy,
            },
            &kinds(ModuleJoinMatch::default()),
        )
        .unwrap();
        assert_eq!(plan.deletions, [name("layout", "b")]);
        assert_eq!(plan.union_records, [live("device", "tablet")]);
        let layouts = &plan.report[&name("layout", "").kind];
        assert_eq!(layouts.deleted, ["test.layout b"]);
        assert_eq!(
            plan.report[&name("device", "").kind].kept,
            ["test.device tablet"]
        );
        assert!(!plan.report.contains_key(&name("settings", "").kind));
    }

    #[test]
    fn renamed_records_match_the_source_and_report_what_they_lose() {
        let source = [live("layout", "a"), live("tabs", "p")];
        let copy = [live("layout", "z"), live("tabs", "p"), live("tabs", "q")];
        let matched = ModuleJoinMatch {
            renames: vec![RecordKeyRename {
                kind: name("layout", "").kind,
                held: RecordKey::try_new("z".to_owned()).unwrap(),
                taken: RecordKey::try_new("a".to_owned()).unwrap(),
            }],
            replaced: [(name("layout", "").kind, vec![name("layout", "z")])].into(),
            labels: [(name("layout", "z"), "Work".to_owned())].into(),
            losses: [(name("tabs", "p"), vec!["tower:dev".to_owned()])].into(),
            quiet_deletions: vec![name("tabs", "q")],
        };
        let plan = plan_replica_join::execute(
            PlanReplicaJoin {
                source: &source,
                copy: &copy,
            },
            &kinds(matched),
        )
        .unwrap();
        assert_eq!(plan.deletions, [name("tabs", "q")]);
        assert_eq!(plan.report[&name("layout", "").kind].replaced, ["Work"]);
        assert!(!plan.report.contains_key(&name("tabs", "").kind));
        assert_eq!(plan.renames.len(), 1);
    }
}
