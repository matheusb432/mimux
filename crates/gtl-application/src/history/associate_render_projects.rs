use sqlx::SqliteConnection;

#[cqrsy::command]
pub async fn execute(_request: (), connection: &mut SqliteConnection) -> anyhow::Result<()> {
    sqlx::query!(
        "UPDATE git_recent_renders SET project_id = (
            SELECT p.id FROM git_projects p
            JOIN git_project_sources s ON s.source_id = p.source_id
            JOIN git_render_sources r ON r.kind = s.source_kind
                AND r.value = s.source_value
            WHERE r.id = git_recent_renders.source_id
        ) WHERE project_id IS NULL"
    )
    .execute(&mut *connection)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use gtl_wire::viewer::ViewerHistoryFilter;

    use crate::{
        history::{
            associate_render_projects,
            list_recent_render_page::{self, ListRecentRenderPage},
            persistence::seed_recent_render,
        },
        utils::database::git_catalog_connection,
    };

    #[tokio::test]
    async fn associations_use_exact_absolute_paths_and_survive_repeated_backfills() {
        let mut connection = git_catalog_connection().await;
        seed_recent_render(&mut connection, 1, "snapshot").await;
        sqlx::raw_sql(
            "INSERT INTO git_project_sources (source_id, source_kind, source_value)
             VALUES (1, 'directory', '//fixture.invalid/repositories/other-home/gt');
             INSERT INTO git_projects (id, source_id, title) VALUES ('GT', 1, 'git-tools');",
        )
        .execute(&mut connection)
        .await
        .unwrap();
        associate_render_projects::execute((), &mut connection)
            .await
            .unwrap();
        let all =
            list_recent_render_page::execute(&ListRecentRenderPage::default(), &mut connection)
                .await
                .unwrap();
        assert!(all.entries[0].project_id.is_none());
        sqlx::raw_sql(
            "UPDATE git_project_sources SET source_value = '//fixture.invalid/repositories/repos/gt'",
        )
        .execute(&mut connection)
        .await
        .unwrap();
        associate_render_projects::execute((), &mut connection)
            .await
            .unwrap();
        let all =
            list_recent_render_page::execute(&ListRecentRenderPage::default(), &mut connection)
                .await
                .unwrap();
        assert_eq!(all.entries[0].project_id.as_ref().unwrap().as_ref(), "GT");
        associate_render_projects::execute((), &mut connection)
            .await
            .unwrap();
        let filtered = list_recent_render_page::execute(
            &ListRecentRenderPage {
                filter: ViewerHistoryFilter::Project {
                    name: crate::utils::project_name("git-tools"),
                },
                ..Default::default()
            },
            &mut connection,
        )
        .await
        .unwrap();
        assert_eq!(
            filtered.entries[0].project_id.as_ref().unwrap().as_ref(),
            "GT"
        );
        let unassociated = list_recent_render_page::execute(
            &ListRecentRenderPage {
                filter: ViewerHistoryFilter::Unassociated,
                ..Default::default()
            },
            &mut connection,
        )
        .await
        .unwrap();
        assert_eq!(
            unassociated.entries,
            Vec::<crate::history::persistence::RecentRenderRecord>::new()
        );
    }
}
