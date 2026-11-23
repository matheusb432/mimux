use mimux_application::apps::{
    LocalAppState, list_apps,
    mount_app::{self, MountApp, MountAppError},
};
use mimux_models::{
    ProjectId,
    apps::{AppActivationToken, AppId, AppLink},
};
use mimux_wire::pb::{self, ErrorDetail, ErrorReason, app_service_server::AppService};
use tonic::{Code, Request, Response, Status};

use crate::{
    apps::socket::{self, AppRequestError, RevealAnswer},
    connections::{ConnectionAccess, ConnectionRequestOrigin, ConnectionSecurity},
    grpc::{error_detail, invalid_argument, logged_status, status},
    state::AppState,
};

#[derive(Clone)]
pub(super) struct AppApi {
    state: AppState,
}

impl AppApi {
    pub(super) const fn new(state: AppState) -> Self {
        Self { state }
    }
}

#[tonic::async_trait]
impl AppService for AppApi {
    async fn list_apps(
        &self,
        _: Request<pb::ListAppsRequest>,
    ) -> Result<Response<pb::ListAppsResponse>, Status> {
        let listings = list_apps::execute(
            list_apps::ListApps,
            &self.state.apps,
            &self.state.app_starts,
            &self.state.app_sockets,
        )
        .await;
        let icons = futures_util::future::join_all(listings.iter().map(|listing| {
            self.state
                .app_items
                .listing_icon(&listing.app, listing.state == LocalAppState::Ready)
        }))
        .await;
        Ok(Response::new(pb::ListAppsResponse {
            apps: listings
                .into_iter()
                .zip(icons)
                .map(|(listing, icon)| pb::LocalApp {
                    id: listing.app.id.to_string(),
                    name: listing.app.name.to_string(),
                    start_command: listing
                        .app
                        .start
                        .map_or_default(|start| start.argv().to_vec()),
                    state: local_app_state(listing.state).into(),
                    icon: icon.as_ref().map(Into::into),
                })
                .collect(),
        }))
    }

    async fn mount_app(
        &self,
        request: Request<pb::MountAppRequest>,
    ) -> Result<Response<pb::MountAppResponse>, Status> {
        let unpaired = || Status::unauthenticated("Pair this browser to continue.");
        let access = request
            .extensions()
            .get::<ConnectionAccess>()
            .cloned()
            .ok_or_else(unpaired)?;
        let security = request
            .extensions()
            .get::<ConnectionSecurity>()
            .cloned()
            .ok_or_else(unpaired)?;
        let origin = request
            .extensions()
            .get::<ConnectionRequestOrigin>()
            .cloned()
            .unwrap_or_else(|| ConnectionRequestOrigin::served_here(&security.local_origin));
        let request = request.into_inner();
        let command = MountApp {
            app: AppId::try_new(request.app_id).map_err(|_| invalid_argument("app_id"))?,
            link: AppLink::try_new(request.link).map_err(|_| invalid_argument("link"))?,
            project: request
                .project_id
                .map(ProjectId::try_new)
                .transpose()
                .map_err(|_| invalid_argument("project_id"))?,
        };
        let mounted = mount_app::execute(
            command,
            &self.state.apps,
            &self.state.app_starts,
            &self.state.app_sockets,
            &self.state.app_starter,
            &self.state.db,
        )
        .await
        .map_err(|error| mount_app_status(&error))?;
        let link = mounted.link.clone();
        let issued = security
            .issue_app_grant(mounted, &origin, access)
            .await
            .map_err(|error| {
                logged_status(
                    "issuing an app grant failed",
                    &error,
                    Code::Internal,
                    "the app could not be opened",
                    error_detail(ErrorReason::Unexpected),
                )
            })?;
        Ok(Response::new(pb::MountAppResponse {
            url: mimux_wire::apps::mounted_url(&issued.credential, &link),
            grant_age_ms: u64::try_from(issued.age.as_millis()).unwrap_or(u64::MAX),
        }))
    }

    async fn reveal_app(
        &self,
        request: Request<pb::RevealAppRequest>,
    ) -> Result<Response<pb::RevealAppResponse>, Status> {
        let request = request.into_inner();
        let id = AppId::try_new(request.app_id).map_err(|_| invalid_argument("app_id"))?;
        let link = AppLink::try_new(request.link).map_err(|_| invalid_argument("link"))?;
        let activation_token = request
            .activation_token
            .map(AppActivationToken::try_new)
            .transpose()
            .map_err(|_| invalid_argument("activation_token"))?;
        let app = self.state.apps.get(&id).ok_or_else(app_not_found)?;
        match socket::reveal(&app.socket, &link, activation_token.as_ref()).await {
            Ok(RevealAnswer::Revealed) => {
                self.state.app_items.revealed(id, link);
                Ok(Response::new(pb::RevealAppResponse {}))
            }
            Ok(RevealAnswer::LinkNotFound) => Err(status(
                Code::NotFound,
                "the app cannot show that link",
                error_detail(ErrorReason::AppLinkNotFound),
            )),
            Ok(RevealAnswer::WindowUnavailable) => Err(status(
                Code::Unavailable,
                "the app cannot show its window",
                error_detail(ErrorReason::AppWindowUnavailable),
            )),
            Err(AppRequestError::Socket(error)) if error.is_stopped() => Err(app_stopped()),
            Err(error) => Err(logged_status(
                "revealing an app's link failed",
                &format!("{error:#}"),
                Code::Unavailable,
                "the app cannot be reached",
                error_detail(ErrorReason::AppUnreachable),
            )),
        }
    }
}

fn app_not_found() -> Status {
    status(
        Code::NotFound,
        "app was not found",
        error_detail(ErrorReason::AppNotFound),
    )
}

fn app_stopped() -> Status {
    status(
        Code::Unavailable,
        "the app is not running",
        error_detail(ErrorReason::AppStopped),
    )
}

const fn local_app_state(state: LocalAppState) -> pb::LocalAppState {
    match state {
        LocalAppState::Ready => pb::LocalAppState::Ready,
        LocalAppState::Stopped => pb::LocalAppState::Stopped,
        LocalAppState::Unreachable => pb::LocalAppState::Unreachable,
        LocalAppState::Starting => pb::LocalAppState::Starting,
        LocalAppState::StartFailed => pb::LocalAppState::StartFailed,
    }
}

fn mount_app_status(error: &MountAppError) -> Status {
    match error {
        MountAppError::AppNotFound(_) => app_not_found(),
        MountAppError::ProjectNotFound(project_id) => status(
            Code::NotFound,
            "project was not found",
            ErrorDetail {
                project_id: Some(project_id.clone().into_inner()),
                ..error_detail(ErrorReason::ProjectNotFound)
            },
        ),
        MountAppError::ProjectPathUnusable(project_id) => status(
            Code::FailedPrecondition,
            "the project's path cannot scope an app",
            ErrorDetail {
                project_id: Some(project_id.clone().into_inner()),
                ..error_detail(ErrorReason::AppProjectPathUnusable)
            },
        ),
        MountAppError::Stopped => app_stopped(),
        MountAppError::StartFailed(_) => logged_status(
            "starting an app failed",
            &DisplayChain(error),
            Code::Unavailable,
            "the app did not start",
            error_detail(ErrorReason::AppStartFailed),
        ),
        MountAppError::Unreachable(_) => logged_status(
            "reaching an app failed",
            &DisplayChain(error),
            Code::Unavailable,
            "the app cannot be reached",
            error_detail(ErrorReason::AppUnreachable),
        ),
        MountAppError::Unexpected(_) => logged_status(
            "mounting an app failed",
            &DisplayChain(error),
            Code::Internal,
            "the app could not be opened",
            error_detail(ErrorReason::Unexpected),
        ),
    }
}

/// Shows an error with its causes, as logs need them.
struct DisplayChain<'error>(&'error MountAppError);

impl std::fmt::Display for DisplayChain<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}", self.0)?;
        let mut source = std::error::Error::source(self.0);
        while let Some(cause) = source {
            write!(formatter, ": {cause}")?;
            source = cause.source();
        }
        Ok(())
    }
}
