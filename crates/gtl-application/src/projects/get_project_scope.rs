use gtl_models::{
    failure::{ErrorMeta, ProjectFailure},
    projects::scope::{ProjectScope, ProjectScopeFilter},
};

use crate::ports::{ProjectScopeLoadError, ProjectScopeStore};

#[derive(Debug, Clone, Copy)]
pub struct GetProjectScope;

/// Returns `None` when no default scope is stored.
#[cqrsy::query]
pub fn execute(
    _: GetProjectScope,
    store: &impl ProjectScopeStore,
) -> Result<Option<ProjectScope>, ProjectScopeLoadError> {
    store.load()
}

#[derive(Debug, thiserror::Error, ErrorMeta)]
pub enum ResolveProjectScopeError {
    #[error(transparent)]
    #[meta(transparent)]
    Load(#[from] ProjectScopeLoadError),
    #[error("no default project scope is set")]
    #[meta(failure = ProjectFailure::ScopeUnset)]
    Unset,
}

/// Returns the scope that narrows a query using `filter`, or `None` when it covers every project.
/// `ProjectScopeFilter::All` never reads the store, so an unreadable scope cannot block it.
pub fn resolve(
    filter: ProjectScopeFilter,
    store: &impl ProjectScopeStore,
) -> Result<Option<ProjectScope>, ResolveProjectScopeError> {
    match filter {
        ProjectScopeFilter::DefaultScope => Ok(store.load()?),
        ProjectScopeFilter::DefaultScopeOnly => store
            .load()?
            .map(Some)
            .ok_or(ResolveProjectScopeError::Unset),
        ProjectScopeFilter::All => Ok(None),
    }
}

#[cfg(test)]
mod tests {
    use gtl_models::projects::catalogue::ProjectId;

    use super::*;

    #[derive(Clone)]
    struct StoredScope(Option<ProjectScope>);

    impl ProjectScopeStore for StoredScope {
        fn load(&self) -> Result<Option<ProjectScope>, ProjectScopeLoadError> {
            Ok(self.0.clone())
        }

        fn replace(&self, _: Option<&ProjectScope>) -> anyhow::Result<()> {
            anyhow::bail!("resolving a scope never writes it")
        }
    }

    #[derive(Clone)]
    struct UnreadableScope;

    impl ProjectScopeStore for UnreadableScope {
        fn load(&self) -> Result<Option<ProjectScope>, ProjectScopeLoadError> {
            Err(anyhow::anyhow!("scope file is unreadable").into())
        }

        fn replace(&self, _: Option<&ProjectScope>) -> anyhow::Result<()> {
            anyhow::bail!("resolving a scope never writes it")
        }
    }

    fn scope(ids: &[&str]) -> ProjectScope {
        ProjectScope::try_new(
            ids.iter()
                .map(|id| ProjectId::try_new(*id).unwrap())
                .collect(),
        )
        .unwrap()
    }

    #[test]
    fn default_scope_filter_uses_the_stored_scope_or_covers_every_project_without_one() {
        let stored = StoredScope(Some(scope(&["API", "WEB"])));

        assert_eq!(
            resolve(ProjectScopeFilter::DefaultScope, &stored).unwrap(),
            Some(scope(&["API", "WEB"]))
        );
        assert_eq!(
            resolve(ProjectScopeFilter::DefaultScope, &StoredScope(None)).unwrap(),
            None
        );
    }

    #[test]
    fn default_scope_only_filter_requires_a_stored_scope() {
        let stored = StoredScope(Some(scope(&["API"])));

        assert_eq!(
            resolve(ProjectScopeFilter::DefaultScopeOnly, &stored).unwrap(),
            Some(scope(&["API"]))
        );
        assert!(matches!(
            resolve(ProjectScopeFilter::DefaultScopeOnly, &StoredScope(None)),
            Err(ResolveProjectScopeError::Unset)
        ));
    }

    #[test]
    fn all_filter_ignores_the_stored_scope_without_reading_it() {
        assert_eq!(
            resolve(ProjectScopeFilter::All, &UnreadableScope).unwrap(),
            None
        );
        assert!(resolve(ProjectScopeFilter::DefaultScope, &UnreadableScope).is_err());
    }
}
