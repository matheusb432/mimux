//! Core's record kinds, which core registers with the replica module: each one's value travels as
//! its message in core's wire contract, reads from core's tables, and applies through
//! [`WorkspaceStore`].

use std::collections::BTreeMap;

use anyhow::Context as _;
use mimux_models::workspace::{
    SharedId, WorkspaceRecord, WorkspaceRecordId, WorkspaceRecordKind, match_workspace,
};
use mimux_replica_application::ports::{
    ModuleJoinMatch, RecordKeyRename, RecordKindReads, RecordKindWrites, RecordKinds,
    ReplicaConnection,
};
use mimux_replica_models::{
    EncodedRecordValue, RecordEnvelope, RecordKey, RecordKindMerge, RecordKindSpec, RecordName,
    ReplicaApplyRefusal, ReplicaVersion,
};
use mimux_wire::{
    DecodeWorkspaceRecordError, decode_workspace_record, decode_workspace_record_value,
    encode_workspace_record, encode_workspace_record_value,
};
use sqlx::Row as _;

use super::{
    records,
    store::{decode_record_id, live_records},
    workspace_store::{WorkspaceApplied, WorkspaceStore},
};

/// Core's kinds, applying through `store`.
pub struct CoreRecordKinds<S> {
    store: S,
    specs: Vec<RecordKindSpec>,
}

/// What a join or an import does with a kind's records the boxes hold differently: paired devices
/// and their passcodes are a union, so a phone paired with either box works on both and stays
/// locked on both; built-ins, settings, tools' layouts, and the profile order are on every box;
/// the rest are replaced.
const fn merge(kind: WorkspaceRecordKind) -> RecordKindMerge {
    match kind {
        WorkspaceRecordKind::PairedDevice | WorkspaceRecordKind::PairedDevicePasscode => {
            RecordKindMerge::Union
        }
        WorkspaceRecordKind::TerminalBuiltInAction
        | WorkspaceRecordKind::TerminalWidgetControl
        | WorkspaceRecordKind::SystemSettings
        | WorkspaceRecordKind::TerminalToolLayout
        | WorkspaceRecordKind::ProfileOrder => RecordKindMerge::Fixed,
        WorkspaceRecordKind::TerminalAction
        | WorkspaceRecordKind::TerminalKeybar
        | WorkspaceRecordKind::CmdPaletteMenu
        | WorkspaceRecordKind::TerminalControls
        | WorkspaceRecordKind::TerminalLayout
        | WorkspaceRecordKind::Project
        | WorkspaceRecordKind::ProjectTabs
        | WorkspaceRecordKind::Profile
        | WorkspaceRecordKind::ProfileProjects => RecordKindMerge::Replaced,
    }
}

impl<S> CoreRecordKinds<S> {
    /// Core's kinds in the order a page applies their values.
    pub fn new(store: S) -> anyhow::Result<Self> {
        let specs = WorkspaceRecordKind::ALL
            .into_iter()
            .map(|kind| {
                Ok(RecordKindSpec {
                    name: kind
                        .name()
                        .with_context(|| format!("naming the {kind:?} kind"))?,
                    merge: merge(kind),
                })
            })
            .collect::<anyhow::Result<_>>()?;
        Ok(Self { store, specs })
    }
}

fn record_name(id: &WorkspaceRecordId) -> anyhow::Result<RecordName> {
    id.record_name()
        .with_context(|| format!("naming the record {id}"))
}

/// Core's records as the replica layer carries them.
pub fn core_envelopes(records: &[WorkspaceRecord]) -> anyhow::Result<Vec<RecordEnvelope>> {
    records
        .iter()
        .map(|record| {
            encode_workspace_record(record).with_context(|| format!("carrying {}", record.id()))
        })
        .collect()
}

/// Core's records among `records`, read as core's values.
pub fn core_records(records: &[RecordEnvelope]) -> anyhow::Result<Vec<WorkspaceRecord>> {
    records
        .iter()
        .filter(|record| WorkspaceRecordKind::parse(record.name.kind.as_str()).is_some())
        .map(|record| {
            decode_workspace_record(record).with_context(|| format!("reading {}", record.name))
        })
        .collect()
}

impl<S: Send + Sync + 'static> RecordKinds for CoreRecordKinds<S> {
    type Applied = (WorkspaceRecordKind, WorkspaceApplied);

    fn kinds(&self) -> &[RecordKindSpec] {
        &self.specs
    }

    fn match_join(
        &self,
        source: &[RecordEnvelope],
        copy: &[RecordEnvelope],
    ) -> anyhow::Result<ModuleJoinMatch> {
        let matched = match_workspace(&core_records(source)?, &core_records(copy)?);
        let mut renames = Vec::with_capacity(matched.identities.len());
        for ((kind, held), taken) in &matched.identities {
            let kinds: &[WorkspaceRecordKind] = if *kind == WorkspaceRecordKind::Profile {
                &[
                    WorkspaceRecordKind::Profile,
                    WorkspaceRecordKind::ProfileProjects,
                ]
            } else {
                std::slice::from_ref(kind)
            };
            for kind in kinds {
                renames.push(RecordKeyRename {
                    kind: kind.name().context("naming a renamed kind")?,
                    held: RecordKey::try_new(held.to_string())
                        .context("keying a renamed record")?,
                    taken: RecordKey::try_new(taken.to_string())
                        .context("keying a renamed record")?,
                });
            }
        }
        renames.sort_by(|left, right| {
            (&left.kind, &left.held, &left.taken).cmp(&(&right.kind, &right.held, &right.taken))
        });
        let mut replaced: BTreeMap<_, Vec<RecordName>> = BTreeMap::new();
        for id in &matched.replaced {
            let name = record_name(id)?;
            replaced.entry(name.kind.clone()).or_default().push(name);
        }
        Ok(ModuleJoinMatch {
            renames,
            replaced,
            labels: matched
                .labels
                .iter()
                .map(|(id, label)| Ok((record_name(id)?, label.clone())))
                .collect::<anyhow::Result<_>>()?,
            losses: matched
                .losses
                .iter()
                .map(|(id, lost)| Ok((record_name(id)?, lost.clone())))
                .collect::<anyhow::Result<_>>()?,
            quiet_deletions: matched
                .lists
                .iter()
                .map(record_name)
                .collect::<anyhow::Result<_>>()?,
        })
    }
}

impl<S: Send + Sync + 'static, C: ReplicaConnection> RecordKindReads<C> for CoreRecordKinds<S> {
    async fn live_records(&self, connection: &mut C) -> anyhow::Result<Vec<RecordName>> {
        sqlx::query(live_records!())
            .fetch_all(connection.sqlite())
            .await
            .context("listing core's live records")?
            .iter()
            .map(|row| {
                RecordName::try_from_parts(row.try_get(0)?, row.try_get(1)?)
                    .context("naming a live core record")
            })
            .collect()
    }

    async fn read(
        &self,
        name: &RecordName,
        connection: &mut C,
    ) -> anyhow::Result<Option<EncodedRecordValue>> {
        let id = decode_record_id(name.kind.as_str(), name.key.as_str())?;
        Ok(records::read_value(connection.sqlite(), &id)
            .await?
            .as_ref()
            .map(encode_workspace_record_value))
    }
}

impl<T, S: WorkspaceStore<T> + 'static> RecordKindWrites<T> for CoreRecordKinds<S> {
    async fn apply(
        &self,
        name: &RecordName,
        value: Option<&EncodedRecordValue>,
        version: Option<&ReplicaVersion>,
        tx: &mut T,
    ) -> anyhow::Result<Result<Self::Applied, ReplicaApplyRefusal>> {
        let Ok(id) = WorkspaceRecordId::try_from_record_name(name) else {
            return Ok(Err(ReplicaApplyRefusal::Invalid(format!(
                "{name} names no record of core's"
            ))));
        };
        let value = match value
            .map(|value| decode_workspace_record_value(id.kind(), value))
            .transpose()
        {
            Ok(value) => value,
            Err(DecodeWorkspaceRecordError::Invalid(error)) => {
                return Ok(Err(ReplicaApplyRefusal::Invalid(error.to_string())));
            }
            Err(error) => return Ok(Err(ReplicaApplyRefusal::Unreadable(error.to_string()))),
        };
        Ok(self
            .store
            .apply(&id, value.as_ref(), version, tx)
            .await?
            .map(|applied| (id.kind(), applied)))
    }

    async fn rename_key(&self, rename: &RecordKeyRename, tx: &mut T) -> anyhow::Result<()> {
        let kind = WorkspaceRecordKind::parse(rename.kind.as_str())
            .with_context(|| format!("{} is not one of core's kinds", rename.kind))?;
        // A profile's projects take their key with the profile.
        if kind == WorkspaceRecordKind::ProfileProjects {
            return Ok(());
        }
        let held = SharedId::try_new(rename.held.as_str().to_owned())
            .context("reading a renamed record's shared ID")?;
        let taken = SharedId::try_new(rename.taken.as_str().to_owned())
            .context("reading a renamed record's shared ID")?;
        self.store.rename_shared_id(kind, &held, &taken, tx).await
    }

    async fn prepare_adoption(&self, tx: &mut T) -> anyhow::Result<()> {
        self.store.clear_project_tabs(tx).await
    }
}

#[cfg(test)]
mod tests;
