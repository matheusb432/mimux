//! Two modules' record kinds as one, so the layer applies, lists, and joins both: each record
//! goes to the module whose kind names it, and the first module's kinds apply first.

use mimux_replica_models::{
    EncodedRecordValue, RecordEnvelope, RecordKindName, RecordKindSpec, RecordName,
    ReplicaApplyRefusal, ReplicaVersion,
};

use crate::ports::{
    ModuleJoinMatch, RecordKeyRename, RecordKindReads, RecordKindWrites, RecordKinds,
};

/// What applying a record changed, in the module that applied it.
#[derive(Debug)]
pub enum CombinedApplied<First, Second> {
    First(First),
    Second(Second),
}

/// `first`'s kinds, then `second`'s.
pub struct CombinedRecordKinds<First, Second> {
    first: First,
    second: Second,
    specs: Vec<RecordKindSpec>,
}

impl<First: RecordKinds, Second: RecordKinds> CombinedRecordKinds<First, Second> {
    /// Combines two modules' kinds.
    ///
    /// # Errors
    ///
    /// Fails when both register a kind of the same name.
    pub fn new(first: First, second: Second) -> anyhow::Result<Self> {
        let mut specs = first.kinds().to_vec();
        for spec in second.kinds() {
            anyhow::ensure!(
                !specs.iter().any(|held| held.name == spec.name),
                "two modules register the record kind {}",
                spec.name
            );
            specs.push(spec.clone());
        }
        Ok(Self {
            first,
            second,
            specs,
        })
    }

    fn in_first(&self, kind: &RecordKindName) -> bool {
        self.first.kinds().iter().any(|spec| spec.name == *kind)
    }

    fn split(&self, records: &[RecordEnvelope]) -> (Vec<RecordEnvelope>, Vec<RecordEnvelope>) {
        records
            .iter()
            .cloned()
            .partition(|record| self.in_first(&record.name.kind))
    }
}

impl<First: RecordKinds, Second: RecordKinds> RecordKinds for CombinedRecordKinds<First, Second> {
    type Applied = CombinedApplied<First::Applied, Second::Applied>;

    fn kinds(&self) -> &[RecordKindSpec] {
        &self.specs
    }

    fn match_join(
        &self,
        source: &[RecordEnvelope],
        copy: &[RecordEnvelope],
    ) -> anyhow::Result<ModuleJoinMatch> {
        let (first_source, second_source) = self.split(source);
        let (first_copy, second_copy) = self.split(copy);
        let mut matched = self.first.match_join(&first_source, &first_copy)?;
        let second = self.second.match_join(&second_source, &second_copy)?;
        matched.renames.extend(second.renames);
        matched.replaced.extend(second.replaced);
        matched.labels.extend(second.labels);
        matched.losses.extend(second.losses);
        matched.quiet_deletions.extend(second.quiet_deletions);
        Ok(matched)
    }
}

impl<C, First, Second> RecordKindReads<C> for CombinedRecordKinds<First, Second>
where
    First: RecordKindReads<C>,
    Second: RecordKindReads<C>,
{
    async fn live_records(&self, connection: &mut C) -> anyhow::Result<Vec<RecordName>> {
        let mut live = self.first.live_records(connection).await?;
        live.extend(self.second.live_records(connection).await?);
        Ok(live)
    }

    async fn read(
        &self,
        name: &RecordName,
        connection: &mut C,
    ) -> anyhow::Result<Option<EncodedRecordValue>> {
        if self.in_first(&name.kind) {
            self.first.read(name, connection).await
        } else {
            self.second.read(name, connection).await
        }
    }
}

impl<T, First, Second> RecordKindWrites<T> for CombinedRecordKinds<First, Second>
where
    First: RecordKindWrites<T>,
    Second: RecordKindWrites<T>,
{
    async fn apply(
        &self,
        name: &RecordName,
        value: Option<&EncodedRecordValue>,
        version: Option<&ReplicaVersion>,
        tx: &mut T,
    ) -> anyhow::Result<Result<Self::Applied, ReplicaApplyRefusal>> {
        if self.in_first(&name.kind) {
            Ok(self
                .first
                .apply(name, value, version, tx)
                .await?
                .map(CombinedApplied::First))
        } else {
            Ok(self
                .second
                .apply(name, value, version, tx)
                .await?
                .map(CombinedApplied::Second))
        }
    }

    async fn rename_key(&self, rename: &RecordKeyRename, tx: &mut T) -> anyhow::Result<()> {
        if self.in_first(&rename.kind) {
            self.first.rename_key(rename, tx).await
        } else {
            self.second.rename_key(rename, tx).await
        }
    }

    async fn prepare_adoption(&self, tx: &mut T) -> anyhow::Result<()> {
        self.first.prepare_adoption(tx).await?;
        self.second.prepare_adoption(tx).await
    }
}
