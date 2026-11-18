//! Saves every open viewer tab so a restarted server restores its tab strip.

use gtl_models::{
    failure::ErrorMeta,
    recipes::{RecipeBatchId, RecipeLabel},
};
use sqlx::{Connection as _, SqliteConnection};

use super::{
    ViewerState,
    session::ViewerSession,
    work::{self, ReserveRecipeError, ReservedRecipeWork},
};
use crate::recipes::{Recipe, recipe_label};

/// One open tab with the order, flags, and label the viewer restores.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedViewerTab {
    pub history_id: Option<super::RenderHistoryId>,
    pub comparison_name: Option<gtl_models::git::GitRevision>,
    pub recipe: Recipe,
    pub label: RecipeLabel,
    pub pinned: bool,
    pub live: bool,
    pub active: bool,
}

#[derive(Debug, thiserror::Error, ErrorMeta)]
pub enum SaveViewerTabsError {
    #[error(transparent)]
    #[meta(private(Internal))]
    Storage(#[from] sqlx::Error),
    #[error(transparent)]
    #[meta(private(Internal))]
    Encode(#[from] serde_json::Error),
    #[error("viewer tab position {position} exceeds the storage range")]
    #[meta(private(Internal))]
    PositionOverflow { position: usize },
}

#[derive(Debug, thiserror::Error, ErrorMeta)]
pub enum LoadViewerTabsError {
    #[error(transparent)]
    #[meta(private(Internal))]
    Storage(#[from] sqlx::Error),
    #[error("saved viewer tab at position {position} has an invalid {field}: {reason}")]
    #[meta(private(DataLoss))]
    InvalidRow {
        position: i64,
        field: &'static str,
        reason: String,
    },
}

/// Lists the session's tabs in strip order.
#[must_use]
pub fn project(session: &ViewerSession) -> Vec<SavedViewerTab> {
    session
        .tabs()
        .map(|tab| SavedViewerTab {
            history_id: tab.history_id,
            comparison_name: tab.comparison_name.clone(),
            recipe: tab.recipe.clone(),
            label: tab.tab.label().clone(),
            pinned: tab.pinned,
            live: tab.tab.live(),
            active: session.active() == Some(tab.tab.id()),
        })
        .collect()
}

/// Replaces the saved tab strip with `tabs`.
pub async fn save(
    connection: &mut SqliteConnection,
    tabs: &[SavedViewerTab],
) -> Result<(), SaveViewerTabsError> {
    let mut transaction = connection.begin_with("BEGIN IMMEDIATE").await?;
    sqlx::query!("DELETE FROM git_viewer_tabs")
        .execute(&mut *transaction)
        .await?;
    for (position, tab) in tabs.iter().enumerate() {
        let stored_position = i64::try_from(position)
            .map_err(|_| SaveViewerTabsError::PositionOverflow { position })?;
        let recipe_json = serde_json::to_string(&tab.recipe)?;
        let label_json = serde_json::to_string(&tab.label)?;
        let history_id = tab.history_id.map(i64::from);
        let comparison_name = tab.comparison_name.as_ref().map(AsRef::<str>::as_ref);
        sqlx::query!(
            "INSERT INTO git_viewer_tabs (position, recipe_json, label_json, pinned, live, active, history_id, comparison_name)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            stored_position,
            recipe_json,
            label_json,
            tab.pinned,
            tab.live,
            tab.active,
            history_id,
            comparison_name,
        )
        .execute(&mut *transaction)
        .await?;
    }
    transaction.commit().await?;
    Ok(())
}

/// Reads the saved tab strip in order.
pub async fn load(
    connection: &mut SqliteConnection,
) -> Result<Vec<SavedViewerTab>, LoadViewerTabsError> {
    let rows = sqlx::query!(
        r#"SELECT position AS "position!", recipe_json, label_json, pinned AS "pinned: bool",
                  live AS "live: bool", active AS "active: bool", history_id, comparison_name
         FROM git_viewer_tabs ORDER BY position"#,
    )
    .fetch_all(&mut *connection)
    .await?;
    rows.into_iter()
        .map(|row| {
            let position = row.position;
            let comparison_name = row
                .comparison_name
                .map(gtl_models::git::GitRevision::try_new)
                .transpose()
                .map_err(|error| LoadViewerTabsError::InvalidRow {
                    position,
                    field: "comparison_name",
                    reason: error.to_string(),
                })?;
            let history_id = row
                .history_id
                .map(super::RenderHistoryId::try_new)
                .transpose()
                .map_err(|error| LoadViewerTabsError::InvalidRow {
                    position,
                    field: "history_id",
                    reason: error.to_string(),
                })?;
            let invalid = |field, error: serde_json::Error| LoadViewerTabsError::InvalidRow {
                position,
                field,
                reason: error.to_string(),
            };
            let recipe: Recipe =
                serde_json::from_str(&row.recipe_json).map_err(|error| invalid("recipe", error))?;
            let label = match row.label_json {
                Some(label) => {
                    serde_json::from_str(&label).map_err(|error| invalid("label", error))?
                }
                None => recipe_label::pending_tab(&recipe),
            };
            Ok(SavedViewerTab {
                history_id,
                comparison_name,
                recipe,
                label,
                pinned: row.pinned,
                live: row.live,
                active: row.active,
            })
        })
        .collect()
}

/// Reopens `tabs` in order and reserves work for every restored tab, the active tab first.
pub fn restore(
    state: &ViewerState,
    tabs: Vec<SavedViewerTab>,
) -> Result<Vec<ReservedRecipeWork>, ReserveRecipeError> {
    state.update(|session| {
        let mut ids = Vec::with_capacity(tabs.len());
        let mut active = None;
        for tab in tabs.into_iter().rev() {
            let id = session
                .restore_labeled(tab.recipe, RecipeBatchId::generate(), tab.label)
                .ok_or(ReserveRecipeError::TabIdentifiersExhausted)?;
            session.restore_history_id(id, tab.history_id);
            session.set_comparison_name(id, tab.comparison_name);
            session.set_live(id, tab.live);
            if tab.pinned {
                session.set_pinned(id, true);
            }
            if tab.active {
                active = Some(id);
            }
            if !ids.contains(&id) {
                ids.insert(0, id);
            }
        }
        if let Some(id) = active {
            session.activate(id);
            ids.retain(|restored| *restored != id);
            ids.insert(0, id);
        }
        ids.into_iter()
            .map(|id| work::reserve_restore_in_session(session, id))
            .collect()
    })?
}

#[cfg(test)]
mod tests {
    use gtl_models::viewer::ViewerTabState;

    use super::*;
    use crate::{
        recipes::{RecipeOp, RecipeTarget},
        utils,
    };

    fn saved(path: &str, pinned: bool, live: bool, active: bool) -> SavedViewerTab {
        let recipe = {
            let mut recipe = utils::viewer::recipe(RecipeOp::Diff {
                target: RecipeTarget::Unpushed { pinned: None },
            });
            crate::utils::viewer::set_root(&mut recipe, utils::repository_root(path));
            recipe
        };
        SavedViewerTab {
            history_id: None,
            comparison_name: None,
            label: utils::viewer::label(path),
            recipe,
            pinned,
            live,
            active,
        }
    }

    #[tokio::test]
    async fn saved_tabs_round_trip_in_strip_order() {
        let mut connection = utils::database::git_catalog_connection().await;
        let tabs = vec![
            saved(
                "//fixture.invalid/repositories/repos/pinned",
                true,
                true,
                false,
            ),
            saved(
                "//fixture.invalid/repositories/repos/active",
                false,
                false,
                true,
            ),
            saved(
                "//fixture.invalid/repositories/repos/other",
                false,
                true,
                false,
            ),
        ];

        save(&mut connection, &tabs).await.unwrap();
        save(&mut connection, &tabs).await.unwrap();

        assert_eq!(load(&mut connection).await.unwrap(), tabs);
    }

    #[tokio::test]
    async fn a_tab_without_a_saved_label_shows_its_pending_label() {
        let mut connection = utils::database::git_catalog_connection().await;
        let tab = saved(
            "//fixture.invalid/repositories/repos/project",
            false,
            false,
            false,
        );
        sqlx::query(
            "INSERT INTO git_viewer_tabs (position, recipe_json, label_json, pinned, live, active) VALUES (0, ?1, NULL, 0, 0, 0)",
        )
        .bind(serde_json::to_string(&tab.recipe).unwrap())
        .execute(&mut connection)
        .await
        .unwrap();

        assert_eq!(
            load(&mut connection).await.unwrap()[0].label,
            recipe_label::pending_tab(&tab.recipe)
        );
    }

    #[tokio::test]
    async fn an_undecodable_recipe_is_reported_with_its_position() {
        let mut connection = utils::database::git_catalog_connection().await;
        sqlx::raw_sql(r#"INSERT INTO git_viewer_tabs (position, recipe_json, label_json, pinned, live, active) VALUES (3, '{"source":{}}', NULL, 0, 0, 0)"#)
            .execute(&mut connection)
            .await
            .unwrap();

        assert!(matches!(
            load(&mut connection).await,
            Err(LoadViewerTabsError::InvalidRow {
                position: 3,
                field: "recipe",
                ..
            })
        ));
    }

    #[test]
    fn restore_reopens_every_tab_and_computes_the_active_one_first() {
        let state = ViewerState::new();
        let tabs = vec![
            saved(
                "//fixture.invalid/repositories/repos/pinned",
                true,
                false,
                false,
            ),
            saved(
                "//fixture.invalid/repositories/repos/active",
                false,
                false,
                true,
            ),
            saved(
                "//fixture.invalid/repositories/repos/live",
                false,
                true,
                false,
            ),
        ];

        let work = restore(&state, tabs.clone()).unwrap();

        state
            .inspect(|session| {
                assert_eq!(project(session), tabs);
                let order = work
                    .iter()
                    .map(|work| {
                        session
                            .tab(work.ticket().tab_id)
                            .unwrap()
                            .recipe
                            .cwd()
                            .cloned()
                            .unwrap()
                    })
                    .collect::<Vec<_>>();
                assert_eq!(
                    order,
                    [
                        "//fixture.invalid/repositories/repos/active",
                        "//fixture.invalid/repositories/repos/pinned",
                        "//fixture.invalid/repositories/repos/live"
                    ]
                    .map(utils::repository_root)
                );
                assert_eq!(session.active(), Some(work[0].ticket().tab_id));
                assert!(
                    session
                        .tabs()
                        .all(|tab| tab.tab.state() == &ViewerTabState::Pending)
                );
                assert_eq!(session.focus_request_version(), None);
            })
            .unwrap();
    }
}
