//! Annotates filesystem discovery results with the current project catalogue state.

use gtl_models::{projects::catalogue::PROJECTS_MAX, repository::traversal::RepositoryTarget};
use gtl_wire::viewer::projects::{
    DiscoveredProjectRepository, ProjectDiscovery, ProjectDiscoveryState,
};
use sqlx::SqliteConnection;

pub struct AnnotateProjectRepositories {
    pub root: String,
    pub repositories: Vec<RepositoryTarget>,
}

#[cqrsy::query]
pub async fn execute(
    request: AnnotateProjectRepositories,
    connection: &mut SqliteConnection,
) -> anyhow::Result<ProjectDiscovery> {
    let AnnotateProjectRepositories { root, repositories } = request;
    anyhow::ensure!(
        repositories.len() <= usize::from(PROJECTS_MAX),
        "too many repositories were discovered"
    );
    let mut discovered = Vec::with_capacity(repositories.len());
    for repository in repositories {
        let source = repository.path.to_string();
        let existing = sqlx::query!(
            r#"SELECT p.id AS "id!", p.paused_at IS NOT NULL AS "paused!: bool",
                p.unmanaged_at IS NOT NULL AS "unmanaged!: bool"
            FROM git_projects p JOIN git_project_sources s USING (source_id)
            WHERE s.source_kind = 'directory' AND s.source_value = ?1"#,
            source,
        )
        .fetch_optional(&mut *connection)
        .await?;
        let state = match existing {
            None => ProjectDiscoveryState::New,
            Some(existing) => {
                let id = existing.id.try_into()?;
                if existing.unmanaged {
                    ProjectDiscoveryState::Unmanaged(id)
                } else if existing.paused {
                    ProjectDiscoveryState::Paused(id)
                } else {
                    ProjectDiscoveryState::Active(id)
                }
            }
        };
        discovered.push(DiscoveredProjectRepository {
            path: repository.path,
            label: repository.label,
            state,
        });
    }
    Ok(ProjectDiscovery {
        root,
        repositories: discovered,
    })
}
