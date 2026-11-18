use gtl_models::{
    failure::{ErrorMeta, Failure, Resource, ViewerFailure},
    paths::ProjectName,
};
use gtl_wire::viewer::RenameViewerSnapshot;
use sqlx::SqliteConnection;

use super::{ViewerState, ViewerStateError};

/// Longest accepted snapshot name, in Unicode scalar values.
pub const SNAPSHOT_NAME_CHARACTERS_MAX: u32 = 200;

#[derive(Debug, thiserror::Error, ErrorMeta)]
pub enum RenameSnapshotError {
    #[error(
        "snapshot name must contain 1 to {} characters on a single line",
        SNAPSHOT_NAME_CHARACTERS_MAX
    )]
    #[meta(failure = ViewerFailure::SnapshotNameInvalid { characters_max: SNAPSHOT_NAME_CHARACTERS_MAX })]
    InvalidName,
    #[error("viewer tab is not available")]
    #[meta(failure = Failure::Gone { resource: Resource::ViewerTab })]
    UnknownTab,
    #[error("wait for the snapshot to be saved before renaming it")]
    #[meta(failure = ViewerFailure::SnapshotPending)]
    NotSaved,
    #[error("the saved snapshot is no longer available")]
    #[meta(failure = Failure::Gone { resource: Resource::Snapshot })]
    HistoryMissing,
    #[error(transparent)]
    #[meta(transparent)]
    State(#[from] ViewerStateError),
    #[error(transparent)]
    #[meta(private(Internal))]
    Unexpected(#[from] anyhow::Error),
}

#[cqrsy::command]
pub async fn execute(
    request: &RenameViewerSnapshot,
    state: &ViewerState,
    connection: &mut SqliteConnection,
) -> Result<(), RenameSnapshotError> {
    let text = request.name.trim();
    if text.chars().count() > SNAPSHOT_NAME_CHARACTERS_MAX as usize
        || text.chars().any(char::is_control)
    {
        return Err(RenameSnapshotError::InvalidName);
    }
    let name =
        ProjectName::try_new(text.to_owned()).map_err(|_| RenameSnapshotError::InvalidName)?;
    let history_id = state.inspect(|session| {
        let tab = session
            .tab(request.tab_id)
            .ok_or(RenameSnapshotError::UnknownTab)?;
        tab.history_id.ok_or(RenameSnapshotError::NotSaved)
    })??;
    let recipe_name = name.as_str();
    let history_row_id = i64::from(history_id);
    let changed = sqlx::query!(
        "UPDATE git_recent_renders SET recipe_name = ?1 WHERE id = ?2 AND render_status = 'success'",
        recipe_name,
        history_row_id,
    )
    .execute(&mut *connection)
    .await
    .map_err(anyhow::Error::from)?
    .rows_affected();
    if changed != 1 {
        return Err(RenameSnapshotError::HistoryMissing);
    }
    state.update(|session| session.rename_snapshot(history_id, &name))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use gtl_models::{
        git::CommitCount,
        recipes::{RecipeBatchId, RecipeLabel, RecipeLabelChanges},
        viewer::RenderHistoryId,
    };

    use super::*;
    use crate::{
        history::RecentRenderRecord,
        recipes::{RecipeLabelParts, RecipeOp, RecipeTarget},
        utils,
        viewer::{rename_snapshot, session::CachedView, work},
    };

    fn named(name: &str) -> RecipeLabel {
        RecipeLabel::Named {
            name: utils::project_name(name),
        }
    }

    fn two_commits() -> RecipeLabel {
        RecipeLabel::Changes {
            repository: utils::project_name("project"),
            changes: RecipeLabelChanges::UnpushedCommits {
                count: CommitCount::new(2),
            },
        }
    }

    async fn fixture(
        live: bool,
    ) -> (
        ViewerState,
        SqliteConnection,
        gtl_models::viewer::ViewerTabId,
    ) {
        let mut connection = utils::database::git_catalog_connection().await;
        sqlx::raw_sql(
            "INSERT INTO git_render_sources (id, kind, value, created_at)
             VALUES (1, 'directory', '/repository', '2026-09-20T00:00:00Z');
             INSERT INTO git_recent_renders
             (id, source_id, operation_id, target_id, repo_name, range_label, rendered_at)
             VALUES (1, 1, 1, 1, 'project', 'main..HEAD', '2026-09-20T00:00:00Z');",
        )
        .execute(&mut connection)
        .await
        .unwrap();
        let state = ViewerState::new();
        let recipe = utils::viewer::recipe(RecipeOp::Diff {
            target: RecipeTarget::Unpushed { pinned: None },
        });
        let work = work::reserve_open(&state, recipe.clone(), RecipeBatchId::generate()).unwrap();
        let ticket = work.ticket();
        state
            .update(|session| session.set_live(ticket.tab_id, live))
            .unwrap();
        state
            .update(|session| {
                session.publish_labeled_if_current(
                    ticket,
                    CachedView::new(std::sync::Arc::new(utils::viewer::empty_view())),
                    two_commits(),
                );
                session.bind_snapshot_history(
                    ticket,
                    &RecentRenderRecord {
                        comparison_name: None,
                        id: RenderHistoryId::try_new(1).unwrap(),
                        project_id: None,
                        recipe,
                        repo_name: utils::project_name("project"),
                        label_parts: RecipeLabelParts::UnpushedCommits {
                            count: CommitCount::new(2),
                        },
                        range_label: "main..HEAD".into(),
                        rendered_at: "2026-09-20T00:00:00Z".parse().unwrap(),
                    },
                );
            })
            .unwrap();
        (state, connection, ticket.tab_id)
    }

    #[test]
    fn stored_names_fill_defaults_without_overriding_explicit_open_names() {
        for (explicit, expected) in [(None, "Saved review"), (Some("CLI review"), "CLI review")] {
            let state = ViewerState::new();
            let mut recipe = utils::viewer::recipe(RecipeOp::Diff {
                target: RecipeTarget::Unpushed { pinned: None },
            });
            recipe.name = explicit.map(utils::project_name);
            let work =
                work::reserve_open(&state, recipe.clone(), RecipeBatchId::generate()).unwrap();
            recipe.name = Some(utils::project_name("Saved review"));
            let record = RecentRenderRecord {
                comparison_name: None,
                id: RenderHistoryId::try_new(1).unwrap(),
                project_id: None,
                recipe,
                repo_name: utils::project_name("project"),
                label_parts: RecipeLabelParts::None,
                range_label: "main..HEAD".into(),
                rendered_at: "2026-09-20T00:00:00Z".parse().unwrap(),
            };
            state
                .update(|session| {
                    session.bind_snapshot_history(work.ticket(), &record);
                    let tab = session.tab(work.ticket().tab_id).unwrap();
                    assert_eq!(tab.tab.label(), &named(expected));
                    assert_eq!(tab.recipe.name.as_ref().unwrap().as_str(), expected);
                })
                .unwrap();
        }
    }

    #[tokio::test]
    async fn rename_persists_history_without_changing_tab_identity() {
        let (state, mut connection, tab_id) = fixture(false).await;
        rename_snapshot::execute(
            &RenameViewerSnapshot {
                tab_id,
                name: "  Review auth  ".into(),
            },
            &state,
            &mut connection,
        )
        .await
        .unwrap();
        let stored: String =
            sqlx::query_scalar("SELECT recipe_name FROM git_recent_renders WHERE id = 1")
                .fetch_one(&mut connection)
                .await
                .unwrap();
        assert_eq!(stored, "Review auth");
        state
            .inspect(|session| {
                let tab = session.tab(tab_id).unwrap();
                assert_eq!(tab.tab.label(), &named("Review auth"));
                assert_eq!(tab.recipe.name.as_ref().unwrap().as_str(), "Review auth");
            })
            .unwrap();
    }

    #[tokio::test]
    async fn a_missing_history_record_keeps_the_label() {
        let (state, mut connection, tab_id) = fixture(false).await;
        sqlx::raw_sql("DELETE FROM git_recent_renders")
            .execute(&mut connection)
            .await
            .unwrap();
        assert!(matches!(
            rename_snapshot::execute(
                &RenameViewerSnapshot {
                    tab_id,
                    name: "Lost rename".into()
                },
                &state,
                &mut connection
            )
            .await,
            Err(RenameSnapshotError::HistoryMissing)
        ));
        state
            .inspect(|session| {
                assert_eq!(session.tab(tab_id).unwrap().tab.label(), &two_commits());
            })
            .unwrap();
    }

    #[tokio::test]
    async fn live_tabs_are_renamed_like_every_snapshot() {
        let (state, mut connection, tab_id) = fixture(true).await;

        rename_snapshot::execute(
            &RenameViewerSnapshot {
                tab_id,
                name: "Live name".into(),
            },
            &state,
            &mut connection,
        )
        .await
        .unwrap();

        state
            .inspect(|session| {
                assert_eq!(
                    session.tab(tab_id).unwrap().tab.label(),
                    &named("Live name")
                );
            })
            .unwrap();
    }

    #[tokio::test]
    async fn invalid_names_are_rejected() {
        let (state, mut connection, tab_id) = fixture(false).await;
        for name in [" ".into(), "two\nlines".into(), "a".repeat(201)] {
            assert!(matches!(
                rename_snapshot::execute(
                    &RenameViewerSnapshot { tab_id, name },
                    &state,
                    &mut connection
                )
                .await,
                Err(RenameSnapshotError::InvalidName)
            ));
        }
    }
}
