use gtl_models::projects::catalogue::Project;
use sqlx::SqliteConnection;

use crate::projects::catalogue::with_catalogue;

/// Associates each unassociated render with the git project among `projects` whose directory it
/// read.
#[cqrsy::command]
pub async fn execute(
    projects: &[Project],
    connection: &mut SqliteConnection,
) -> anyhow::Result<()> {
    let mut builder = with_catalogue(projects);
    builder.push(
        " UPDATE git_recent_renders SET project_id = (
            SELECT catalogue.id FROM catalogue
            JOIN git_project_settings settings ON settings.project_id = catalogue.id
            JOIN git_render_sources r ON r.kind = 'directory' AND r.value = catalogue.source_value
            WHERE r.id = git_recent_renders.source_id
        ) WHERE project_id IS NULL",
    );
    builder.build().execute(&mut *connection).await?;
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
        ports::InMemoryProjectCatalogue,
        utils::{add_git_project, catalogue_project, database::git_catalog_connection},
    };

    #[tokio::test]
    async fn associations_use_exact_absolute_paths_and_survive_repeated_backfills() {
        let mut connection = git_catalog_connection().await;
        seed_recent_render(&mut connection, 1, "snapshot").await;
        let catalogue = InMemoryProjectCatalogue::default();
        add_git_project(
            &catalogue,
            &mut connection,
            catalogue_project(
                "GT",
                "git-tools",
                "//fixture.invalid/repositories/other-home/gt",
            ),
        )
        .await;
        associate_render_projects::execute(&catalogue.projects(), &mut connection)
            .await
            .unwrap();
        let all = list_recent_render_page::execute(
            &ListRecentRenderPage::default(),
            &catalogue,
            &mut connection,
        )
        .await
        .unwrap();
        assert!(all.entries[0].project_id.is_none());
        catalogue.insert(catalogue_project(
            "GT",
            "git-tools",
            "//fixture.invalid/repositories/repos/gt",
        ));
        associate_render_projects::execute(&catalogue.projects(), &mut connection)
            .await
            .unwrap();
        let all = list_recent_render_page::execute(
            &ListRecentRenderPage::default(),
            &catalogue,
            &mut connection,
        )
        .await
        .unwrap();
        assert_eq!(all.entries[0].project_id.as_ref().unwrap().as_ref(), "GT");
        associate_render_projects::execute(&catalogue.projects(), &mut connection)
            .await
            .unwrap();
        let filtered = list_recent_render_page::execute(
            &ListRecentRenderPage {
                filter: ViewerHistoryFilter::Project {
                    name: crate::utils::project_name("git-tools"),
                },
                ..Default::default()
            },
            &catalogue,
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
            &catalogue,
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
