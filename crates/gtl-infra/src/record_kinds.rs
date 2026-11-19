//! The git module's record kinds, which it registers with the replica layer: each git project's
//! settings are one record keyed by its project ID. The capture triggers in the git catalog
//! version every local write. A peer's settings for a project core here lacks wait in the table
//! until core holds the project, since no foreign key crosses to core.

use anyhow::Context as _;
use gtl_application::projects::project_settings::decode_tag_patterns;
use gtl_models::projects::{catalogue::ProjectId, comparison::ComparisonBranch};
use gtl_wire::replica::{ProjectSettingsRecordValue, decode_record_value, encode_record_value};
use mimux_replica_application::ports::{
    ModuleJoinMatch, RecordKeyRename, RecordKindReads, RecordKindWrites, RecordKinds,
    ReplicaConnection,
};
use mimux_replica_models::{
    EncodedRecordValue, RecordEnvelope, RecordKindMerge, RecordKindName, RecordKindSpec,
    RecordName, ReplicaApplyRefusal, ReplicaVersion,
};
use sqlx::SqliteConnection;

/// The git module's kinds.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum GitRecordKind {
    ProjectSettings,
}

impl GitRecordKind {
    pub const ALL: [Self; 1] = [Self::ProjectSettings];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ProjectSettings => "git.project_settings",
        }
    }

    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.as_str() == name)
    }
}

/// What applying a git record changed, which the module's caches follow.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GitApplied {
    pub kind: GitRecordKind,
}

/// The git module's kinds.
pub struct GitRecordKinds {
    specs: Vec<RecordKindSpec>,
}

impl GitRecordKinds {
    /// # Errors
    ///
    /// Fails when a kind's name is invalid.
    pub fn new() -> anyhow::Result<Self> {
        let specs = GitRecordKind::ALL
            .into_iter()
            .map(|kind| {
                Ok(RecordKindSpec {
                    name: RecordKindName::try_new(kind.as_str().to_owned())
                        .with_context(|| format!("naming the {kind:?} kind"))?,
                    merge: RecordKindMerge::Replaced,
                })
            })
            .collect::<anyhow::Result<_>>()?;
        Ok(Self { specs })
    }
}

impl RecordKinds for GitRecordKinds {
    type Applied = GitApplied;

    fn kinds(&self) -> &[RecordKindSpec] {
        &self.specs
    }

    /// Project IDs name the same settings on every box, so a join renames nothing; the copy's
    /// settings whose values differ are replaced.
    fn match_join(
        &self,
        source: &[RecordEnvelope],
        copy: &[RecordEnvelope],
    ) -> anyhow::Result<ModuleJoinMatch> {
        let mut match_ = ModuleJoinMatch::default();
        for record in copy
            .iter()
            .filter(|record| GitRecordKind::parse(record.name.kind.as_str()).is_some())
        {
            if source
                .iter()
                .any(|held| held.name == record.name && held.value != record.value)
            {
                match_
                    .replaced
                    .entry(record.name.kind.clone())
                    .or_default()
                    .push(record.name.clone());
            }
        }
        Ok(match_)
    }
}

impl<C: ReplicaConnection> RecordKindReads<C> for GitRecordKinds {
    async fn live_records(&self, connection: &mut C) -> anyhow::Result<Vec<RecordName>> {
        sqlx::query_scalar!(r#"SELECT project_id AS "project_id!" FROM git_project_settings"#)
            .fetch_all(connection.sqlite())
            .await
            .context("listing the git module's live records")?
            .into_iter()
            .map(|id| {
                RecordName::try_from_parts(GitRecordKind::ProjectSettings.as_str().to_owned(), id)
                    .context("naming a live git record")
            })
            .collect()
    }

    async fn read(
        &self,
        name: &RecordName,
        connection: &mut C,
    ) -> anyhow::Result<Option<EncodedRecordValue>> {
        GitRecordKind::parse(name.kind.as_str())
            .with_context(|| format!("{name} is not one of the git module's kinds"))?;
        let Some(row) = sqlx::query!(
            r#"SELECT comparison_branch, favorite AS "favorite!: bool",
                excluded_from_push_all AS "excluded_from_push_all!: bool", tag_patterns_json
            FROM git_project_settings WHERE project_id = ?1"#,
            name.key.as_str(),
        )
        .fetch_optional(connection.sqlite())
        .await?
        else {
            return Ok(None);
        };
        let tag_patterns = row
            .tag_patterns_json
            .map(|json| serde_json::from_str(&json))
            .transpose()
            .context("reading stored tag patterns")?;
        let bytes = encode_record_value(&ProjectSettingsRecordValue {
            comparison_branch: row.comparison_branch,
            favorite: row.favorite,
            excluded_from_push_all: row.excluded_from_push_all,
            tag_patterns,
        })?;
        Ok(Some(EncodedRecordValue::new(bytes)))
    }
}

impl<T: ReplicaConnection> RecordKindWrites<T> for GitRecordKinds {
    async fn apply(
        &self,
        name: &RecordName,
        value: Option<&EncodedRecordValue>,
        _version: Option<&ReplicaVersion>,
        tx: &mut T,
    ) -> anyhow::Result<Result<GitApplied, ReplicaApplyRefusal>> {
        let Some(kind) = GitRecordKind::parse(name.kind.as_str()) else {
            return Ok(Err(ReplicaApplyRefusal::Invalid(format!(
                "{name} names no record of the git module's"
            ))));
        };
        let applied = apply_project_settings(
            name.key.as_str(),
            value.map(EncodedRecordValue::as_bytes),
            tx.sqlite(),
        )
        .await?;
        Ok(applied.map(|()| GitApplied { kind }))
    }

    fn rename_key(
        &self,
        rename: &RecordKeyRename,
        _tx: &mut T,
    ) -> impl std::future::Future<Output = anyhow::Result<()>> {
        std::future::ready(Err(anyhow::anyhow!(
            "the git module names {} the same on every box and renames no key",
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

/// Validates a peer's settings before they reach the table.
fn decode_settings(
    key: &str,
    bytes: &[u8],
) -> Result<(ProjectId, ProjectSettingsRecordValue, Option<String>), ReplicaApplyRefusal> {
    let invalid = |error: &dyn std::fmt::Display| ReplicaApplyRefusal::Invalid(error.to_string());
    let id = ProjectId::try_new(key.to_owned()).map_err(|error| invalid(&error))?;
    let value: ProjectSettingsRecordValue = decode_record_value(bytes)
        .map_err(|error| ReplicaApplyRefusal::Unreadable(error.to_string()))?;
    ComparisonBranch::try_new(value.comparison_branch.clone()).map_err(|error| invalid(&error))?;
    let tag_patterns = value
        .tag_patterns
        .as_ref()
        .map(|patterns| {
            let json = patterns.to_string();
            decode_tag_patterns(&json).map(|_| json)
        })
        .transpose()
        .map_err(|error| invalid(&format!("{error:#}")))?;
    Ok((id, value, tag_patterns))
}

async fn apply_project_settings(
    key: &str,
    bytes: Option<&[u8]>,
    connection: &mut SqliteConnection,
) -> anyhow::Result<Result<(), ReplicaApplyRefusal>> {
    let Some(bytes) = bytes else {
        sqlx::query!(
            "DELETE FROM git_project_settings WHERE project_id = ?1",
            key
        )
        .execute(connection)
        .await?;
        return Ok(Ok(()));
    };
    let (id, value, tag_patterns) = match decode_settings(key, bytes) {
        Ok(decoded) => decoded,
        Err(refusal) => return Ok(Err(refusal)),
    };
    sqlx::query!(
        "INSERT INTO git_project_settings
            (project_id, comparison_branch, favorite, excluded_from_push_all, tag_patterns_json)
        VALUES (?1, ?2, ?3, ?4, ?5)
        ON CONFLICT (project_id) DO UPDATE SET
            comparison_branch = excluded.comparison_branch,
            favorite = excluded.favorite,
            excluded_from_push_all = excluded.excluded_from_push_all,
            tag_patterns_json = excluded.tag_patterns_json",
        id.as_ref(),
        value.comparison_branch,
        value.favorite,
        value.excluded_from_push_all,
        tag_patterns,
    )
    .execute(connection)
    .await?;
    Ok(Ok(()))
}

#[cfg(test)]
mod tests;
