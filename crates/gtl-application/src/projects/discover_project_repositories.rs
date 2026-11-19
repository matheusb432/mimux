//! Annotates filesystem discovery results with the current project catalogue state.

use gtl_models::{
    projects::catalogue::{PROJECTS_MAX, ProjectStatus},
    repository::traversal::RepositoryTarget,
};
use gtl_wire::viewer::projects::{
    DiscoveredProjectRepository, ProjectDiscovery, ProjectDiscoveryState,
};
use sqlx::SqliteConnection;

use super::catalogue::has_settings;
use crate::ports::ProjectCatalogue;

pub struct AnnotateProjectRepositories {
    pub root: String,
    pub repositories: Vec<RepositoryTarget>,
}

#[cqrsy::query]
pub async fn execute(
    request: AnnotateProjectRepositories,
    catalogue: &dyn ProjectCatalogue,
    connection: &mut SqliteConnection,
) -> anyhow::Result<ProjectDiscovery> {
    let AnnotateProjectRepositories { root, repositories } = request;
    anyhow::ensure!(
        repositories.len() <= usize::from(PROJECTS_MAX),
        "too many repositories were discovered"
    );
    let projects = catalogue.list_catalogue_projects().await?;
    let mut discovered = Vec::with_capacity(repositories.len());
    for repository in repositories {
        let source = repository.path.to_string();
        let held = projects
            .iter()
            .find(|project| project.metadata.source.as_ref() == source);
        // A catalogue project the module keeps no settings for is one an import restores.
        let state = match held {
            None => ProjectDiscoveryState::New,
            Some(held) if !has_settings(held.id.as_ref(), connection).await? => {
                ProjectDiscoveryState::Unmanaged(held.id.clone())
            }
            Some(held) if held.status == ProjectStatus::Paused => {
                ProjectDiscoveryState::Paused(held.id.clone())
            }
            Some(held) => ProjectDiscoveryState::Active(held.id.clone()),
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
