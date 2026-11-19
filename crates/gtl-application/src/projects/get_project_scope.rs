use gtl_models::{
    failure::{ErrorMeta, ProjectFailure},
    projects::scope::{ProjectScope, ProjectScopeFilter},
};

use crate::ports::{ProjectCatalogue, ProjectCatalogueAccessError};

#[derive(Debug, Clone, Copy)]
pub struct GetProjectScope;

/// Returns the active mimux profile's projects, or `None` when no profile is active.
#[cqrsy::query]
pub async fn execute(
    _: GetProjectScope,
    catalogue: &dyn ProjectCatalogue,
) -> Result<Option<ProjectScope>, ProjectCatalogueAccessError> {
    catalogue.get_catalogue_default_scope().await
}

#[derive(Debug, thiserror::Error, ErrorMeta)]
pub enum ResolveProjectScopeError {
    #[error(transparent)]
    #[meta(transparent)]
    Catalogue(#[from] ProjectCatalogueAccessError),
    #[error("no mimux profile is active")]
    #[meta(failure = ProjectFailure::ScopeUnset)]
    Unset,
}

/// Returns the scope that narrows a query using `filter`, or `None` when it covers every project.
/// `ProjectScopeFilter::All` never reads the catalogue's scope.
pub async fn resolve(
    filter: ProjectScopeFilter,
    catalogue: &dyn ProjectCatalogue,
) -> Result<Option<ProjectScope>, ResolveProjectScopeError> {
    match filter {
        ProjectScopeFilter::DefaultScope => Ok(catalogue.get_catalogue_default_scope().await?),
        ProjectScopeFilter::DefaultScopeOnly => catalogue
            .get_catalogue_default_scope()
            .await?
            .map(Some)
            .ok_or(ResolveProjectScopeError::Unset),
        ProjectScopeFilter::All => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use gtl_models::projects::catalogue::ProjectId;

    use super::*;
    use crate::ports::InMemoryProjectCatalogue;

    fn scope(ids: &[&str]) -> ProjectScope {
        ProjectScope::try_new(
            ids.iter()
                .map(|id| ProjectId::try_new(*id).unwrap())
                .collect(),
        )
        .unwrap()
    }

    fn catalogue(scope: Option<ProjectScope>) -> InMemoryProjectCatalogue {
        let catalogue = InMemoryProjectCatalogue::default();
        catalogue.set_default_scope(scope);
        catalogue
    }

    #[tokio::test]
    async fn default_scope_filter_uses_the_profile_scope_or_covers_every_project_without_one() {
        assert_eq!(
            resolve(
                ProjectScopeFilter::DefaultScope,
                &catalogue(Some(scope(&["API", "WEB"])))
            )
            .await
            .unwrap(),
            Some(scope(&["API", "WEB"]))
        );
        assert_eq!(
            resolve(ProjectScopeFilter::DefaultScope, &catalogue(None))
                .await
                .unwrap(),
            None
        );
    }

    #[tokio::test]
    async fn default_scope_only_filter_requires_an_active_profile() {
        assert_eq!(
            resolve(
                ProjectScopeFilter::DefaultScopeOnly,
                &catalogue(Some(scope(&["API"])))
            )
            .await
            .unwrap(),
            Some(scope(&["API"]))
        );
        assert!(matches!(
            resolve(ProjectScopeFilter::DefaultScopeOnly, &catalogue(None)).await,
            Err(ResolveProjectScopeError::Unset)
        ));
    }

    #[tokio::test]
    async fn all_filter_ignores_the_profile_scope() {
        assert_eq!(
            resolve(ProjectScopeFilter::All, &catalogue(Some(scope(&["API"]))))
                .await
                .unwrap(),
            None
        );
    }
}
