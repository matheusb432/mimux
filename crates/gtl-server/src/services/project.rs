mod catalogue;

use gtl_application::{
    ports::{ProjectCatalogueDataError, ProjectCatalogueUnavailableError, ProjectClientError},
    projects::{
        RepoSyncResult, SyncExit, SyncStatus,
        catalogue::{ProjectCatalogueError, create_project, get_project, list_projects},
        get_project_repository::{self, GetProjectRepository},
        get_project_scope::{self, GetProjectScope},
        list_viewer_projects,
        project_settings::{self, ProjectSettingsReader},
        pull_repositories, push_repositories,
        set_project_status::{self, SetProjectStatus},
    },
};
use gtl_models::{
    failure::ProjectFailure,
    git::GitEffectMode,
    paths::ProjectName,
    projects::{
        catalogue::{ProjectId, ProjectStatus, ProjectStatusFilter},
        scope::{ProjectScope, ProjectScopeFilter},
    },
};
use gtl_wire::{
    proto::project_scope::{decode_scope_filter, encode_scope},
    v1::{self, project_service_server::ProjectService},
};
use tonic::{Request, Response, Status};

use super::{
    repository::status_results,
    status::{GrpcResultExt as _, invalid_request, status},
};
use crate::state::AppState;

pub(crate) struct ProjectGrpcService {
    state: AppState,
}

impl ProjectGrpcService {
    pub(crate) const fn new(state: AppState) -> Self {
        Self { state }
    }
}

#[tonic::async_trait]
impl ProjectService for ProjectGrpcService {
    async fn update_project_favorite(
        &self,
        request: Request<v1::UpdateProjectFavoriteRequest>,
    ) -> Result<Response<v1::UpdateProjectFavoriteResponse>, Status> {
        use gtl_application::projects::update_project_favorite;
        use gtl_wire::viewer::{FieldUpdate, projects::UpdateProjectFavorite};

        let request = request.into_inner();
        let request = UpdateProjectFavorite {
            project_id: request
                .project_id
                .try_into()
                .map_err(|_| invalid_request("project_id"))?,
            favorite: request
                .favorite
                .map_or(FieldUpdate::Unchanged, FieldUpdate::Update),
        };
        let mut connection = self
            .state
            .database
            .connection()
            .await
            .map_err(|error| catalogue::lock_error(&error))?;
        update_project_favorite::execute(&request, &mut connection)
            .await
            .into_grpc()?;
        Ok(Response::new(v1::UpdateProjectFavoriteResponse {}))
    }

    async fn get_project_settings(
        &self,
        request: Request<v1::GetProjectSettingsRequest>,
    ) -> Result<Response<v1::GetProjectSettingsResponse>, Status> {
        use gtl_application::projects::get_project_settings;
        use gtl_wire::proto::project_settings::encode_tag_patterns;

        let project_id = request
            .into_inner()
            .project_id
            .try_into()
            .map_err(|_| invalid_request("project_id"))?;
        let mut connection = self
            .state
            .database
            .connection()
            .await
            .map_err(|error| catalogue::lock_error(&error))?;
        let settings = get_project_settings::execute(&project_id, &mut connection)
            .await
            .into_grpc()?;
        Ok(Response::new(v1::GetProjectSettingsResponse {
            excluded_from_push_all: settings.excluded_from_push_all,
            tag_patterns: settings.tag_patterns.as_ref().map(encode_tag_patterns),
        }))
    }

    async fn update_project_settings(
        &self,
        request: Request<v1::UpdateProjectSettingsRequest>,
    ) -> Result<Response<v1::UpdateProjectSettingsResponse>, Status> {
        use gtl_application::projects::update_project_settings::{self, UpdateProjectSettings};
        use gtl_wire::{
            proto::project_settings::decode_tag_patterns,
            v1::update_project_settings_request::TagPatternsUpdate, viewer::FieldUpdate,
        };

        let request = request.into_inner();
        let tag_patterns = match request.tag_patterns_update {
            None => FieldUpdate::Unchanged,
            Some(TagPatternsUpdate::TagPatterns(patterns)) => FieldUpdate::Update(
                decode_tag_patterns(patterns).map_err(|_| invalid_request("tag_patterns"))?,
            ),
            Some(TagPatternsUpdate::UseDefaultTagPatterns(true)) => FieldUpdate::Clear,
            Some(TagPatternsUpdate::UseDefaultTagPatterns(false)) => {
                return Err(invalid_request("use_default_tag_patterns"));
            }
        };
        let request = UpdateProjectSettings {
            project_id: request
                .project_id
                .try_into()
                .map_err(|_| invalid_request("project_id"))?,
            excluded_from_push_all: request
                .excluded_from_push_all
                .map_or(FieldUpdate::Unchanged, FieldUpdate::Update),
            tag_patterns,
        };
        let mut connection = self
            .state
            .database
            .connection()
            .await
            .map_err(|error| catalogue::lock_error(&error))?;
        update_project_settings::execute(&request, &mut connection)
            .await
            .into_grpc()?;
        Ok(Response::new(v1::UpdateProjectSettingsResponse {}))
    }

    async fn update_project_box_sync(
        &self,
        request: Request<v1::UpdateProjectBoxSyncRequest>,
    ) -> Result<Response<v1::UpdateProjectBoxSyncResponse>, Status> {
        use gtl_application::projects::update_project_box_sync::{self, UpdateProjectBoxSync};

        let request = request.into_inner();
        let request = UpdateProjectBoxSync {
            project_id: request
                .project_id
                .try_into()
                .map_err(|_| invalid_request("project_id"))?,
            enabled: request.enabled,
        };
        let mut connection = self
            .state
            .database
            .connection()
            .await
            .map_err(|error| catalogue::lock_error(&error))?;
        update_project_box_sync::execute(&request, &mut connection)
            .await
            .into_grpc()?;
        self.state.project_branches.pushed(request.project_id);
        Ok(Response::new(v1::UpdateProjectBoxSyncResponse {}))
    }

    async fn create_project(
        &self,
        request: Request<v1::CreateProjectRequest>,
    ) -> Result<Response<v1::CreateProjectResponse>, Status> {
        let request = catalogue::create_request(request.into_inner())?;
        let mut connection = self
            .state
            .database
            .connection()
            .await
            .map_err(|error| catalogue::lock_error(&error))?;
        create_project::execute(
            &request,
            self.state.database.project_catalogue().as_ref(),
            &mut connection,
        )
        .await
        .into_grpc()?;
        Ok(Response::new(v1::CreateProjectResponse {
            project_id: request.id.to_string(),
        }))
    }

    async fn get_project(
        &self,
        request: Request<v1::GetProjectRequest>,
    ) -> Result<Response<v1::GetProjectResponse>, Status> {
        let id = request
            .into_inner()
            .project_id
            .try_into()
            .map_err(|_| invalid_request("project_id"))?;
        let mut connection = self
            .state
            .database
            .connection()
            .await
            .map_err(|error| catalogue::lock_error(&error))?;
        let project = get_project::execute(
            &id,
            self.state.database.project_catalogue().as_ref(),
            &mut connection,
        )
        .await
        .into_grpc()?;
        Ok(Response::new(catalogue::get_response(project)))
    }

    async fn get_project_repository(
        &self,
        request: Request<v1::GetProjectRepositoryRequest>,
    ) -> Result<Response<v1::GetProjectRepositoryResponse>, Status> {
        let request = GetProjectRepository {
            id: request
                .into_inner()
                .project_id
                .try_into()
                .map_err(|_| invalid_request("project_id"))?,
        };
        let mut connection = self
            .state
            .database
            .connection()
            .await
            .map_err(|error| catalogue::lock_error(&error))?;
        let repository = get_project_repository::execute(
            &request,
            self.state.database.project_catalogue().as_ref(),
            &mut connection,
        )
        .await
        .into_grpc()?;
        Ok(Response::new(v1::GetProjectRepositoryResponse {
            repository_root: repository.to_string(),
        }))
    }

    async fn list_active_projects(
        &self,
        _: Request<v1::ListActiveProjectsRequest>,
    ) -> Result<Response<v1::ListActiveProjectsResponse>, Status> {
        let mut connection = self
            .state
            .database
            .connection()
            .await
            .map_err(|error| catalogue::lock_error(&error))?;
        let projects = list_projects::execute(
            ProjectStatusFilter::Active,
            self.state.database.project_catalogue().as_ref(),
            &mut connection,
        )
        .await
        .into_grpc()?;
        Ok(Response::new(v1::ListActiveProjectsResponse {
            projects: projects.into_iter().map(catalogue::project).collect(),
        }))
    }

    async fn pause_project(
        &self,
        request: Request<v1::PauseProjectRequest>,
    ) -> Result<Response<v1::PauseProjectResponse>, Status> {
        let request = request.into_inner();
        let request = SetProjectStatus {
            id: request
                .project_id
                .try_into()
                .map_err(|_| invalid_request("project_id"))?,
            status: ProjectStatus::Paused,
            mode: catalogue::mode(request.mode)?,
        };
        let mut connection = self
            .state
            .database
            .connection()
            .await
            .map_err(|error| catalogue::lock_error(&error))?;
        let result = set_project_status::execute(
            &request,
            self.state.database.project_catalogue().as_ref(),
            &mut connection,
        )
        .await
        .into_grpc()?;
        Ok(Response::new(v1::PauseProjectResponse {
            outcome: catalogue::outcome(result.outcome),
            target_status: catalogue::status(result.target_status),
        }))
    }

    async fn resume_project(
        &self,
        request: Request<v1::ResumeProjectRequest>,
    ) -> Result<Response<v1::ResumeProjectResponse>, Status> {
        let request = request.into_inner();
        let request = SetProjectStatus {
            id: request
                .project_id
                .try_into()
                .map_err(|_| invalid_request("project_id"))?,
            status: ProjectStatus::Active,
            mode: catalogue::mode(request.mode)?,
        };
        let mut connection = self
            .state
            .database
            .connection()
            .await
            .map_err(|error| catalogue::lock_error(&error))?;
        let result = set_project_status::execute(
            &request,
            self.state.database.project_catalogue().as_ref(),
            &mut connection,
        )
        .await
        .into_grpc()?;
        Ok(Response::new(v1::ResumeProjectResponse {
            outcome: catalogue::outcome(result.outcome),
            target_status: catalogue::status(result.target_status),
        }))
    }

    async fn manage_projects(
        &self,
        _request: Request<v1::ManageProjectsRequest>,
    ) -> Result<Response<v1::ManageProjectsResponse>, Status> {
        Err(Status::unimplemented(
            "core's project list owns membership: run `mimux project manage`",
        ))
    }

    async fn unmanage_projects(
        &self,
        _request: Request<v1::UnmanageProjectsRequest>,
    ) -> Result<Response<v1::UnmanageProjectsResponse>, Status> {
        Err(Status::unimplemented(
            "core's project list owns membership: run `mimux project unmanage`",
        ))
    }

    async fn push_project_repositories(
        &self,
        request: Request<v1::PushProjectRepositoriesRequest>,
    ) -> Result<Response<v1::PushProjectRepositoriesResponse>, Status> {
        let request = request.into_inner();
        let mode = effect_mode(request.dry_run);
        let request = push_repositories::PushRepositories {
            mode,
            scope: resolve_scope(&self.state, request.scope_filter).await?,
        };
        let state = self.state.clone();
        let user_settings = project_settings_reader(&state).await?;
        let result =
            push_repositories::execute(request, &state.git, &state.projects, &user_settings)
                .await
                .into_grpc()?;
        if mode == GitEffectMode::Apply {
            state.project_branches.pushed_every();
        }

        Ok(Response::new(push_response(
            result.selected,
            result.excluded,
            result.exit,
        )))
    }

    type WatchProjectBranchesStream = crate::project_branches::ProjectBranchUpdates;

    async fn watch_project_branches(
        &self,
        request: Request<v1::WatchProjectBranchesRequest>,
    ) -> Result<Response<Self::WatchProjectBranchesStream>, Status> {
        let scope_filter = request.into_inner().scope_filter;
        let filter = if scope_filter == v1::ProjectScopeFilter::Unspecified as i32 {
            ProjectScopeFilter::DefaultScope
        } else {
            decode_scope_filter(scope_filter).map_err(|_| invalid_request("scope_filter"))?
        };
        crate::project_branches::ProjectBranchWatches::new(&self.state)
            .watch(filter)
            .map(Response::new)
    }

    async fn push_project_branch(
        &self,
        request: Request<v1::PushProjectBranchRequest>,
    ) -> Result<Response<v1::PushProjectBranchResponse>, Status> {
        use gtl_application::projects::push_project_branch::{self, PushProjectBranch};

        let project_id: ProjectId = request
            .into_inner()
            .project_id
            .try_into()
            .map_err(|_| invalid_request("project_id"))?;
        let result = push_project_branch::execute(
            PushProjectBranch {
                project_id: project_id.clone(),
                mode: GitEffectMode::Apply,
            },
            &self.state.git,
            &self.state.projects,
        )
        .await
        .into_grpc()?;
        self.state.project_branches.pushed(project_id);
        Ok(Response::new(v1::PushProjectBranchResponse {
            result: Some(sync_result(result)),
        }))
    }

    async fn refresh_project_branches(
        &self,
        _request: Request<v1::RefreshProjectBranchesRequest>,
    ) -> Result<Response<v1::RefreshProjectBranchesResponse>, Status> {
        self.state.project_branches.panel_opened();
        Ok(Response::new(v1::RefreshProjectBranchesResponse {}))
    }

    async fn pull_project_repositories(
        &self,
        request: Request<v1::PullProjectRepositoriesRequest>,
    ) -> Result<Response<v1::PullProjectRepositoriesResponse>, Status> {
        let request = request.into_inner();
        let request = pull_repositories::PullRepositories {
            mode: effect_mode(request.dry_run),
            scope: resolve_scope(&self.state, request.scope_filter).await?,
        };
        let state = self.state.clone();
        let result = pull_repositories::execute(request, &state.git, &state.projects)
            .await
            .into_grpc()?;

        Ok(Response::new(
            sync_response(result.results, result.exit).into(),
        ))
    }

    async fn get_project_repository_statuses(
        &self,
        request: Request<v1::GetProjectRepositoryStatusesRequest>,
    ) -> Result<Response<v1::GetProjectRepositoryStatusesResponse>, Status> {
        let scope = resolve_scope(&self.state, request.into_inner().scope_filter).await?;
        let projects = active_viewer_projects(&self.state, scope.as_ref())
            .await
            .into_grpc()?;
        let results = self
            .state
            .project_statuses
            .fresh(projects)
            .await
            .map_err(|error| status(&error))?
            .into_iter()
            .map(|check| check.repository)
            .collect::<Vec<_>>();
        Ok(Response::new(v1::GetProjectRepositoryStatusesResponse {
            results: status_results(&results),
        }))
    }

    async fn get_project_scope(
        &self,
        _request: Request<v1::GetProjectScopeRequest>,
    ) -> Result<Response<v1::GetProjectScopeResponse>, Status> {
        let scope = get_project_scope::execute(
            GetProjectScope,
            self.state.database.project_catalogue().as_ref(),
        )
        .await
        .into_grpc()?;
        Ok(Response::new(v1::GetProjectScopeResponse {
            scope: scope.as_ref().map(encode_scope),
        }))
    }

    async fn update_project_scope(
        &self,
        _request: Request<v1::UpdateProjectScopeRequest>,
    ) -> Result<Response<v1::UpdateProjectScopeResponse>, Status> {
        Err(status(&ProjectFailure::ScopeFollowsProfile))
    }
}

/// Decodes a request's scope filter and returns the scope it applies, if any.
pub(super) async fn resolve_scope(
    state: &AppState,
    scope_filter: i32,
) -> Result<Option<ProjectScope>, Status> {
    let filter = decode_scope_filter(scope_filter).map_err(|_| invalid_request("scope_filter"))?;
    scope_for_filter(state, filter).await
}

pub(super) async fn scope_for_filter(
    state: &AppState,
    filter: ProjectScopeFilter,
) -> Result<Option<ProjectScope>, Status> {
    get_project_scope::resolve(filter, state.database.project_catalogue().as_ref())
        .await
        .into_grpc()
}

/// The user's settings with the git projects' push-all exclusions and tag patterns applied.
pub(super) async fn project_settings_reader(
    state: &AppState,
) -> Result<ProjectSettingsReader<gtl_infra::user_config::TomlSettingsStore>, Status> {
    let mut connection = state
        .database
        .connection()
        .await
        .map_err(|error| catalogue::lock_error(&error))?;
    let overlay = project_settings::load_overlay(
        state.database.project_catalogue().as_ref(),
        &mut connection,
    )
    .await
    .into_grpc()?;
    Ok(ProjectSettingsReader::new(
        state.user_settings.clone(),
        overlay,
    ))
}

async fn active_viewer_projects(
    state: &AppState,
    scope: Option<&ProjectScope>,
) -> Result<Vec<gtl_wire::viewer::projects::ViewerProject>, ProjectClientError> {
    let catalogue = state.database.catalogue_projects().await.map_err(|error| {
        ProjectClientError::Unavailable(ProjectCatalogueUnavailableError::Dependency(error.into()))
    })?;
    let mut connection = state
        .database
        .connection()
        .await
        .map_err(ProjectCatalogueUnavailableError::Dependency)?;
    list_viewer_projects::by_status(
        ProjectStatusFilter::Active,
        scope,
        &catalogue,
        &mut connection,
    )
    .await
    .map_err(|error| match error {
        error @ ProjectCatalogueError::InvalidData(_) => {
            ProjectClientError::InvalidData(ProjectCatalogueDataError::Dependency(error.into()))
        }
        error => ProjectClientError::Unavailable(ProjectCatalogueUnavailableError::Dependency(
            error.into(),
        )),
    })
}

const fn effect_mode(dry_run: bool) -> GitEffectMode {
    if dry_run {
        GitEffectMode::DryRun
    } else {
        GitEffectMode::Apply
    }
}

struct ProjectRepositorySyncSummary {
    results: Vec<v1::RepositorySyncResult>,
    exit: i32,
}

fn sync_response(results: Vec<RepoSyncResult>, exit: SyncExit) -> ProjectRepositorySyncSummary {
    ProjectRepositorySyncSummary {
        results: results.into_iter().map(sync_result).collect(),
        exit: sync_exit(exit),
    }
}

fn push_response(
    selected: Vec<RepoSyncResult>,
    excluded: Vec<ProjectName>,
    exit: SyncExit,
) -> v1::PushProjectRepositoriesResponse {
    v1::PushProjectRepositoriesResponse {
        selected: selected.into_iter().map(sync_result).collect(),
        exit: sync_exit(exit),
        excluded_project_names: excluded.into_iter().map(|name| name.to_string()).collect(),
    }
}

fn sync_exit(exit: SyncExit) -> i32 {
    (match exit {
        SyncExit::Clean => v1::ProjectSyncExit::Clean,
        SyncExit::Warn => v1::ProjectSyncExit::Warning,
        SyncExit::Fail => v1::ProjectSyncExit::Failed,
    }) as i32
}

impl From<ProjectRepositorySyncSummary> for v1::PullProjectRepositoriesResponse {
    fn from(response: ProjectRepositorySyncSummary) -> Self {
        Self {
            results: response.results,
            exit: response.exit,
        }
    }
}

pub(super) fn sync_result(result: RepoSyncResult) -> v1::RepositorySyncResult {
    v1::RepositorySyncResult {
        project_name: result.name.to_string(),
        branch: result.branch.map(|branch| branch.to_string()),
        status: match result.status {
            SyncStatus::Skip => v1::RepositorySyncStatus::Skip,
            SyncStatus::UpToDate => v1::RepositorySyncStatus::UpToDate,
            SyncStatus::Pushed => v1::RepositorySyncStatus::Pushed,
            SyncStatus::WouldPush => v1::RepositorySyncStatus::WouldPush,
            SyncStatus::Pulled => v1::RepositorySyncStatus::Pulled,
            SyncStatus::WouldPull => v1::RepositorySyncStatus::WouldPull,
            SyncStatus::Warn => v1::RepositorySyncStatus::Warning,
            SyncStatus::Fail => v1::RepositorySyncStatus::Failed,
        } as i32,
        detail: result.detail,
    }
}

#[cfg(test)]
mod tests {
    use gtl_application::projects::push_repositories::PushRepositoriesError;
    use gtl_models::git::BranchName;

    use super::*;

    #[test]
    fn sync_projection_preserves_the_closed_status_and_exit() {
        let response = push_response(
            vec![RepoSyncResult {
                name: ProjectName::try_new("git-tools").unwrap(),
                branch: Some(BranchName::try_new("main").unwrap()),
                status: SyncStatus::WouldPush,
                detail: "ahead by 2".into(),
            }],
            vec![ProjectName::try_new("example-project").unwrap()],
            SyncExit::Warn,
        );

        assert_eq!(response.exit(), v1::ProjectSyncExit::Warning);
        assert_eq!(
            response.selected[0].status(),
            v1::RepositorySyncStatus::WouldPush
        );
        assert_eq!(response.excluded_project_names, ["example-project"]);
    }

    #[test]
    fn invalid_push_settings_map_to_failed_precondition() {
        let status = super::super::status::status(&PushRepositoriesError::Settings(
            gtl_application::ports::UserSettingsConfigurationError::new(
                "//fixture.invalid/repositories/tmp/config.toml".into(),
                anyhow::anyhow!("bad project settings"),
            )
            .into(),
        ));

        assert_eq!(status.code(), tonic::Code::FailedPrecondition);
        assert_eq!(
            super::super::status::decoded_failure(&status),
            Some(gtl_models::failure::Failure::Settings(
                gtl_models::failure::SettingsFailure::Invalid {
                    path: "//fixture.invalid/repositories/tmp/config.toml".into(),
                    diagnostic: gtl_models::failure::ExternalDiagnostic::new(
                        "bad project settings"
                    ),
                }
            ))
        );
    }
}
