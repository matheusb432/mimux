//! The persisted recent-render row shape and its [`Recipe`] codec: the single
//! place that maps the recipe model onto the relational columns of
//! `recent_renders` and its `render_sources` / `render_operations` /
//! `render_targets` vocabulary tables.

use std::num::NonZeroU32;

use gtl_models::{
    git::{CommitCount, GitHead, GitRevision},
    paths::ProjectName,
    recipes::RecipeLabel,
    timestamps::MachineTimestamp,
    viewer::RenderHistoryId,
};
use sqlx::{Row as _, sqlite::SqliteRow};

use crate::recipes::{
    PinnedRange, Recipe, RecipeLabelParts, RecipeOp, RecipeSource, RecipeTarget, TextRecipeSource,
    recipe_label,
};

/// The `render_sources.kind` value for a repository addressed by directory.
pub(super) const SOURCE_KIND_DIRECTORY: &str = "directory";
/// The `render_sources.kind` value for stored diff text addressed by its identity.
pub(super) const SOURCE_KIND_TEXT: &str = "text";
const OPERATION_TEXT: &str = "text";

/// One persisted render recipe with its stable row identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecentRenderRecord {
    pub comparison_name: Option<gtl_models::git::GitRevision>,
    pub project_id: Option<gtl_models::projects::catalogue::ProjectId>,
    pub id: RenderHistoryId,
    pub recipe: Recipe,
    pub repo_name: ProjectName,
    pub label_parts: RecipeLabelParts,
    /// The Git range the render compared, as Git spells it.
    pub range_label: String,
    pub rendered_at: MachineTimestamp,
}

impl RecentRenderRecord {
    /// Names the render as a snapshot tab of it would.
    #[must_use]
    pub fn label(&self) -> RecipeLabel {
        recipe_label::rendered(
            &self.recipe,
            self.repo_name.clone(),
            self.label_parts.clone(),
        )
    }
}

/// The nullable `recent_renders` label-part columns of one successful render.
pub(super) struct LabelPartColumns {
    pub(super) commit_count: Option<i64>,
    pub(super) merge_branch: Option<String>,
    pub(super) merge_upstream: Option<String>,
}

impl LabelPartColumns {
    pub(super) fn from_parts(parts: &RecipeLabelParts) -> anyhow::Result<Self> {
        Ok(match parts {
            RecipeLabelParts::None => Self {
                commit_count: None,
                merge_branch: None,
                merge_upstream: None,
            },
            RecipeLabelParts::UnpushedCommits { count } => Self {
                commit_count: Some(i64::try_from(count.into_inner())?),
                merge_branch: None,
                merge_upstream: None,
            },
            RecipeLabelParts::Merge { branch, upstream } => Self {
                commit_count: None,
                merge_branch: Some(branch.to_string()),
                merge_upstream: Some(upstream.to_string()),
            },
        })
    }

    fn try_into_parts(self) -> Result<RecipeLabelParts, String> {
        match (self.commit_count, self.merge_branch, self.merge_upstream) {
            (None, None, None) => Ok(RecipeLabelParts::None),
            (Some(count), None, None) => Ok(RecipeLabelParts::UnpushedCommits {
                count: CommitCount::new(
                    u64::try_from(count).map_err(|error| format!("commit count: {error}"))?,
                ),
            }),
            (None, Some(branch), Some(upstream)) => Ok(RecipeLabelParts::Merge {
                branch: GitHead::try_from(branch)
                    .map_err(|error| format!("merge branch: {error}"))?,
                upstream: GitRevision::try_new(upstream)
                    .map_err(|error| format!("merge upstream: {error}"))?,
            }),
            _ => Err("expected a commit count, both merge heads, or neither".to_owned()),
        }
    }
}

/// The relational projection of one [`Recipe`], ready to bind as SQL
/// parameters. Operation and target names match the seeded
/// `render_operations` / `render_targets` rows.
pub(super) struct RecipeColumns {
    pub(super) source_kind: &'static str,
    pub(super) source_value: String,
    pub(super) operation: &'static str,
    pub(super) target: Option<&'static str>,
    pub(super) argument: Option<String>,
    pub(super) pinned: Option<PinnedRange>,
    pub(super) recipe_name: Option<ProjectName>,
}

impl RecipeColumns {
    pub(super) fn from_recipe(recipe: &Recipe) -> Self {
        let (source_kind, source_value, op) = match &recipe.source {
            RecipeSource::LocalRepo { root, op } => {
                (SOURCE_KIND_DIRECTORY, root.display().to_string(), op)
            }
            RecipeSource::Text(text) => {
                return Self {
                    source_kind: SOURCE_KIND_TEXT,
                    source_value: text.id.to_string(),
                    operation: OPERATION_TEXT,
                    target: None,
                    argument: None,
                    pinned: None,
                    recipe_name: recipe.name.clone(),
                };
            }
        };
        let (operation, target, argument, pinned) = match op {
            RecipeOp::Diff { target } => {
                let (target_name, argument, pinned) = target_columns(target);
                ("diff", Some(target_name), argument, pinned)
            }
            RecipeOp::MergeDiff { base, pinned } => (
                "merge_diff",
                None,
                base.as_ref().map(ToString::to_string),
                pinned.clone(),
            ),
        };
        Self {
            source_kind,
            source_value,
            operation,
            target,
            argument,
            pinned,
            recipe_name: recipe.name.clone(),
        }
    }
}

impl RecipeColumns {
    pub(super) fn pinned_base(&self) -> Option<&str> {
        self.pinned.as_ref().map(|pin| pin.base.as_ref())
    }

    pub(super) fn pinned_head(&self) -> Option<&str> {
        self.pinned.as_ref().map(|pin| pin.head.as_ref())
    }
}

fn target_columns(target: &RecipeTarget) -> (&'static str, Option<String>, Option<PinnedRange>) {
    match target {
        RecipeTarget::Unpushed { pinned } => ("unpushed", None, pinned.clone()),
        RecipeTarget::Base { rev } => ("base", Some(rev.to_string()), None),
        RecipeTarget::Commit { rev } => ("commit", Some(rev.to_string()), None),
        RecipeTarget::Range { range, pinned } => ("range", Some(range.to_string()), pinned.clone()),
        RecipeTarget::Merge { base, pinned } => ("merge", Some(base.to_string()), pinned.clone()),
        RecipeTarget::Last { count, pinned } => ("last", Some(count.to_string()), pinned.clone()),
    }
}

/// One raw joined `recent_renders` row, before identity and recipe validation.
///
/// Recent-render queries select each field under its own name, as
/// [`RECENT_RENDER_SELECT`] does.
pub(super) struct RecentRenderRow {
    pub(super) project_id: Option<String>,
    pub(super) id: i64,
    pub(super) source_kind: String,
    pub(super) source_value: String,
    pub(super) operation: String,
    pub(super) target: Option<String>,
    pub(super) argument: Option<String>,
    pub(super) pinned_base: Option<String>,
    pub(super) pinned_head: Option<String>,
    pub(super) recipe_name: Option<String>,
    pub(super) repo_name: String,
    pub(super) range_label: String,
    pub(super) commit_count: Option<i64>,
    pub(super) merge_branch: Option<String>,
    pub(super) merge_upstream: Option<String>,
    pub(super) rendered_at: String,
    pub(super) comparison_name: Option<String>,
}

/// The joined recent-render columns, named after the [`RecentRenderRow`] fields
/// they decode into.
pub(super) const RECENT_RENDER_SELECT: &str = "
SELECT r.id, s.kind AS source_kind, s.value AS source_value, o.name AS operation,
       t.name AS target, r.argument, r.pinned_base, r.pinned_head, r.recipe_name,
       r.repo_name, r.range_label, r.commit_count, r.merge_branch, r.merge_upstream,
       r.rendered_at, r.project_id, r.comparison_name
FROM git_recent_renders r
JOIN git_render_sources s ON s.id = r.source_id
JOIN git_render_operations o ON o.id = r.operation_id
LEFT JOIN git_render_targets t ON t.id = r.target_id";

impl sqlx::FromRow<'_, SqliteRow> for RecentRenderRow {
    fn from_row(row: &SqliteRow) -> sqlx::Result<Self> {
        Ok(Self {
            id: row.try_get("id")?,
            source_kind: row.try_get("source_kind")?,
            source_value: row.try_get("source_value")?,
            operation: row.try_get("operation")?,
            target: row.try_get("target")?,
            argument: row.try_get("argument")?,
            pinned_base: row.try_get("pinned_base")?,
            pinned_head: row.try_get("pinned_head")?,
            recipe_name: row.try_get("recipe_name")?,
            repo_name: row.try_get("repo_name")?,
            range_label: row.try_get("range_label")?,
            commit_count: row.try_get("commit_count")?,
            merge_branch: row.try_get("merge_branch")?,
            merge_upstream: row.try_get("merge_upstream")?,
            rendered_at: row.try_get("rendered_at")?,
            project_id: row.try_get("project_id")?,
            comparison_name: row.try_get("comparison_name")?,
        })
    }
}

impl RecentRenderRow {
    pub(super) fn try_into_record(self) -> Result<RecentRenderRecord, RecentRenderRowError> {
        let id = RenderHistoryId::try_new(self.id)
            .map_err(|_| RecentRenderRowError::Id { id: self.id })?;
        let recipe = self
            .decode_recipe()
            .map_err(|reason| RecentRenderRowError::Recipe {
                id: self.id,
                reason,
            })?;
        let project_id = self
            .project_id
            .map(gtl_models::projects::catalogue::ProjectId::try_new)
            .transpose()
            .map_err(|error| RecentRenderRowError::Project {
                id: self.id,
                reason: error.to_string(),
            })?;
        let label_parts = LabelPartColumns {
            commit_count: self.commit_count,
            merge_branch: self.merge_branch,
            merge_upstream: self.merge_upstream,
        }
        .try_into_parts()
        .map_err(|reason| RecentRenderRowError::LabelParts {
            id: self.id,
            reason,
        })?;
        Ok(RecentRenderRecord {
            comparison_name: self
                .comparison_name
                .map(GitRevision::try_new)
                .transpose()
                .map_err(|error| RecentRenderRowError::Recipe {
                    id: self.id,
                    reason: error.to_string(),
                })?,
            project_id,
            id,
            recipe,
            label_parts,
            repo_name: ProjectName::try_new(self.repo_name).map_err(|error| {
                RecentRenderRowError::ProjectName {
                    id: self.id,
                    field: "repo_name",
                    reason: error.to_string(),
                }
            })?,
            range_label: self.range_label,
            rendered_at: MachineTimestamp::try_from(self.rendered_at).map_err(|error| {
                RecentRenderRowError::Timestamp {
                    id: self.id,
                    reason: error.to_string(),
                }
            })?,
        })
    }

    fn decode_recipe(&self) -> Result<Recipe, String> {
        let name = self
            .recipe_name
            .clone()
            .map(ProjectName::try_new)
            .transpose()
            .map_err(|error| format!("recipe name is invalid: {error}"))?;
        let root = match self.source_kind.as_str() {
            SOURCE_KIND_DIRECTORY => {
                gtl_models::paths::RepositoryRoot::try_new(self.source_value.clone().into())
                    .map_err(|error| format!("source repository root is invalid: {error}"))?
            }
            SOURCE_KIND_TEXT if self.operation == OPERATION_TEXT => {
                return Ok(Recipe {
                    source: RecipeSource::Text(TextRecipeSource {
                        id: gtl_models::diffs::DiffTextId::try_new(self.source_value.clone())
                            .map_err(|error| format!("source text identity is invalid: {error}"))?,
                        label: ProjectName::try_new(self.repo_name.clone())
                            .map_err(|error| format!("text label is invalid: {error}"))?,
                    }),
                    name,
                });
            }
            other => return Err(format!("unknown project-source kind '{other}'")),
        };
        let pinned = match (&self.pinned_base, &self.pinned_head) {
            (Some(base), Some(head)) => Some(PinnedRange {
                base: base
                    .as_str()
                    .try_into()
                    .map_err(|error| format!("pinned base is invalid: {error}"))?,
                head: head
                    .as_str()
                    .try_into()
                    .map_err(|error| format!("pinned head is invalid: {error}"))?,
            }),
            (None, None) => None,
            _ => return Err("pinned base and head must be present together".into()),
        };
        let op = match self.operation.as_str() {
            "diff" => RecipeOp::Diff {
                target: self.decode_target(pinned)?,
            },
            "merge_diff" => RecipeOp::MergeDiff {
                base: self
                    .argument
                    .clone()
                    .map(gtl_models::git::GitRevision::try_new)
                    .transpose()
                    .map_err(|_| "merge-diff base revision is empty".to_owned())?,
                pinned,
            },
            other => return Err(format!("unknown render operation '{other}'")),
        };
        Ok(Recipe {
            source: RecipeSource::LocalRepo { root, op },
            name,
        })
    }

    fn decode_target(&self, pinned: Option<PinnedRange>) -> Result<RecipeTarget, String> {
        let target = self.target.as_deref().ok_or("diff row carries no target")?;
        let argument = || {
            self.argument
                .clone()
                .ok_or_else(|| format!("target '{target}' requires an argument"))
        };
        if (target == "base" || target == "commit") && pinned.is_some() {
            return Err(format!("target '{target}' does not accept a pin"));
        }
        Ok(match target {
            "unpushed" => RecipeTarget::Unpushed { pinned },
            "base" => RecipeTarget::Base {
                rev: gtl_models::git::GitRevision::try_new(argument()?)
                    .map_err(|_| "target 'base' revision is empty".to_owned())?,
            },
            "commit" => RecipeTarget::Commit {
                rev: gtl_models::git::GitRevision::try_new(argument()?)
                    .map_err(|_| "target 'commit' revision is empty".to_owned())?,
            },
            "range" => RecipeTarget::Range {
                range: gtl_models::git::GitRange::try_new(argument()?)
                    .map_err(|_| "target 'range' expression is empty".to_owned())?,
                pinned,
            },
            "merge" => RecipeTarget::Merge {
                base: gtl_models::git::GitRevision::try_new(argument()?)
                    .map_err(|_| "target 'merge' base revision is empty".to_owned())?,
                pinned,
            },
            "last" => RecipeTarget::Last {
                count: argument()?
                    .parse::<NonZeroU32>()
                    .map_err(|error| format!("target 'last' count is invalid: {error}"))?,
                pinned,
            },
            other => return Err(format!("unknown diff target '{other}'")),
        })
    }
}

/// Reports a persisted `recent_renders` row that fails identity or recipe
/// validation, for the recent-render operations to wrap.
#[derive(Debug, thiserror::Error)]
pub enum RecentRenderRowError {
    #[error("recent_renders row id {id} has an invalid project: {reason}")]
    Project { id: i64, reason: String },
    #[error("recent_renders row id {id} violates the positive-ID invariant")]
    Id { id: i64 },
    #[error("recent_renders row id {id} holds an undecodable recipe: {reason}")]
    Recipe { id: i64, reason: String },
    #[error("recent_renders row id {id} holds undecodable label parts: {reason}")]
    LabelParts { id: i64, reason: String },
    #[error("recent_renders row id {id} has invalid {field}: {reason}")]
    ProjectName {
        id: i64,
        field: &'static str,
        reason: String,
    },
    #[error("recent_renders row id {id} has an invalid rendered_at timestamp: {reason}")]
    Timestamp { id: i64, reason: String },
}

/// Inserts one minimal named unpushed-diff render row under `id`, sharing a
/// single seeded project source across calls.
#[cfg(test)]
pub(super) async fn seed_recent_render(
    connection: &mut sqlx::SqliteConnection,
    id: i64,
    name: &str,
) {
    sqlx::query(
        "INSERT OR IGNORE INTO git_render_sources (id, kind, value, created_at)
         VALUES (7, 'directory', '//fixture.invalid/repositories/repos/gt', '2026-07-11T00:00:00Z')",
    )
    .execute(&mut *connection)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO git_recent_renders
           (id, source_id, operation_id, target_id, pinned_base, pinned_head,
            recipe_name, repo_name, range_label, rendered_at)
         VALUES (?1, 7, 1, 1, ?2, ?3, ?4, 'git-tools', 'main..HEAD', '2026-07-11T00:00:00Z')",
    )
    .bind(id)
    .bind(format!("{id:040x}"))
    .bind(format!("{:040x}", id + 1_000))
    .bind(name)
    .execute(&mut *connection)
    .await
    .unwrap();
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU32;

    use super::*;
    use crate::{
        history::{list_recent_render_page, record_render},
        ports::InMemoryProjectCatalogue,
        utils::FixedClock,
    };

    async fn assert_round_trips(recipe: &Recipe) {
        let mut connection = crate::utils::database::git_catalog_connection().await;
        let mut view = crate::utils::viewer::empty_view();
        view.commits = vec![crate::utils::diffs::commit("abc1234")];
        let label_parts = RecipeLabelParts::from_view(recipe, &view);
        record_render::execute(
            &record_render::RecordRender {
                comparison_name: None,
                recipe: recipe.clone(),
                repo_name: crate::utils::project_name("gt"),
                range_label: "main..HEAD".into(),
                label_parts: label_parts.clone(),
            },
            &mut connection,
            &FixedClock::from_raw("2026-07-11T00:00:00Z"),
        )
        .await
        .unwrap();

        let entries = list_recent_render_page::execute(
            &list_recent_render_page::ListRecentRenderPage::default(),
            &InMemoryProjectCatalogue::default(),
            &mut connection,
        )
        .await
        .unwrap()
        .entries;

        assert_eq!(entries.len(), 1, "recipe {recipe:?} persists one row");
        assert_eq!(&entries[0].recipe, recipe, "recipe survives the row codec");
        assert_eq!(
            entries[0].label_parts, label_parts,
            "label parts survive the row codec"
        );
    }

    /// The row codec is the persistence contract: every operation and target
    /// shape, with the label parts its render computes, must survive a
    /// record -> list round trip unchanged.
    #[tokio::test]
    async fn every_recipe_shape_round_trips_through_the_relational_codec() {
        let pin = Some(crate::utils::pinned_range(&"a".repeat(40), &"b".repeat(40)));
        let targets = [
            RecipeTarget::Unpushed {
                pinned: pin.clone(),
            },
            RecipeTarget::Base {
                rev: crate::utils::git_revision("HEAD~2"),
            },
            RecipeTarget::Commit {
                rev: crate::utils::git_revision("abc123"),
            },
            RecipeTarget::Range {
                range: crate::utils::git_range("a..b"),
                pinned: None,
            },
            RecipeTarget::Merge {
                base: crate::utils::git_revision("main"),
                pinned: pin.clone(),
            },
            RecipeTarget::Last {
                count: NonZeroU32::new(3).unwrap(),
                pinned: None,
            },
        ];
        let ops = targets
            .into_iter()
            .map(|target| RecipeOp::Diff { target })
            .chain([
                RecipeOp::MergeDiff {
                    base: Some(crate::utils::git_revision("main")),
                    pinned: None,
                },
                RecipeOp::MergeDiff {
                    base: None,
                    pinned: pin.clone(),
                },
            ]);
        for (index, op) in ops.enumerate() {
            assert_round_trips(&Recipe {
                source: RecipeSource::LocalRepo {
                    root: crate::utils::repository_root("//fixture.invalid/repositories/repos/gt"),
                    op,
                },
                name: (index % 2 == 0).then(|| crate::utils::project_name("named")),
            })
            .await;
        }
    }
}
