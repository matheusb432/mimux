use std::collections::HashMap;

use mimux_replica_models::{RecordKindMerge, RecordKindName, RecordKindSpec};

/// The registered kinds by name: each one's place in the apply order and its merge rule.
pub(crate) struct KindOrder<'kinds> {
    kinds: HashMap<&'kinds RecordKindName, (usize, RecordKindMerge)>,
}

impl<'kinds> KindOrder<'kinds> {
    pub(crate) fn new(specs: &'kinds [RecordKindSpec]) -> Self {
        Self {
            kinds: specs
                .iter()
                .enumerate()
                .map(|(rank, spec)| (&spec.name, (rank, spec.merge)))
                .collect(),
        }
    }

    /// The kind's place in the apply order, or none for a kind this build does not register.
    pub(crate) fn rank(&self, kind: &RecordKindName) -> Option<usize> {
        self.kinds.get(kind).map(|(rank, _)| *rank)
    }

    pub(crate) fn merge(&self, kind: &RecordKindName) -> Option<RecordKindMerge> {
        self.kinds.get(kind).map(|(_, merge)| *merge)
    }
}

/// Why a record of an unregistered kind waits.
pub(crate) fn unknown_kind(kind: &RecordKindName) -> String {
    format!("the kind {kind} is not one this Mimux knows")
}
