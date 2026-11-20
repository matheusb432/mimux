use std::pin::Pin;

use futures_util::{Stream, StreamExt as _, stream};
use mimux_application::profile_terminal_tabs::{
    close_profile_terminal_tabs::{self, CloseProfileTerminalTabsError},
    get_profile_terminal_tabs::{self, GetProfileTerminalTabsError},
    open_profile_terminal_tab::{self, OpenProfileTerminalTabError},
    reorder_project_terminal_tabs::{
        self, ProjectTerminalTabsReorder, ReorderProjectTerminalTabsError,
    },
};
use mimux_models::{HostSession, ProfileId, ProfileTerminalTabs, ProjectId};
use mimux_wire::{
    decode_host_session,
    pb::{
        CloseProfileTerminalTabsRequest, CloseProfileTerminalTabsResponse, ErrorDetail,
        ErrorReason, HostSessionName, OpenProfileTerminalTabRequest,
        OpenProfileTerminalTabResponse, ReorderProjectTerminalTabsRequest,
        ReorderProjectTerminalTabsResponse, WatchProfileTerminalTabsRequest,
        WatchProfileTerminalTabsResponse,
        profile_terminal_tab_service_server::ProfileTerminalTabService,
    },
};
use tonic::{Code, Request, Response, Status};

use crate::{
    grpc::{
        acquire_database_connection, decode_profile_id, error_detail, invalid_argument,
        logged_status, profile_not_found, status,
    },
    state::{AppState, CommittedChange},
};

#[derive(Clone)]
pub(super) struct ProfileTerminalTabApi {
    state: AppState,
}

impl ProfileTerminalTabApi {
    pub(super) const fn new(state: AppState) -> Self {
        Self { state }
    }
}

pub(crate) type TabStream =
    Pin<Box<dyn Stream<Item = Result<WatchProfileTerminalTabsResponse, Status>> + Send + 'static>>;

pub(crate) async fn watch(
    state: &AppState,
    request: WatchProfileTerminalTabsRequest,
) -> Result<TabStream, Status> {
    let profile_id = decode_profile_id(request.profile_id)?;
    let receiver = state.committed_changes.subscribe();
    let initial = load_tabs(state, profile_id).await?;
    let initial = stream::once(async move { Ok(encode_tabs(&initial)) });
    let changes = stream::unfold(
        (receiver, state.clone()),
        move |(mut receiver, state)| async move {
            loop {
                match receiver.recv().await {
                    Ok(CommittedChange::ProfileMembership(changed_profile_id))
                        if changed_profile_id == profile_id => {}
                    Ok(CommittedChange::ProjectCatalog | CommittedChange::ProjectTerminalTabs)
                    | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Ok(
                        CommittedChange::ProfileMembership(_)
                        | CommittedChange::ProfileSettings
                        | CommittedChange::PushSubscriptions
                        | CommittedChange::SystemSettings
                        | CommittedChange::TerminalConfiguration,
                    ) => {
                        continue;
                    }
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => return None,
                }

                let update = load_tabs(&state, profile_id)
                    .await
                    .map(|tabs| encode_tabs(&tabs));
                return Some((update, (receiver, state)));
            }
        },
    );
    Ok(Box::pin(initial.chain(changes)))
}

#[tonic::async_trait]
impl ProfileTerminalTabService for ProfileTerminalTabApi {
    async fn open_profile_terminal_tab(
        &self,
        request: Request<OpenProfileTerminalTabRequest>,
    ) -> Result<Response<OpenProfileTerminalTabResponse>, Status> {
        let request = request.into_inner();
        let profile_id = decode_profile_id(request.profile_id)?;
        let session = decode_host_session(request.host, request.session_name, "session_name")
            .map_err(|error| invalid_argument(error.field()))?;
        let insert_after = request
            .insert_after
            .map(HostSession::try_from)
            .transpose()
            .map_err(|_| invalid_argument("insert_after"))?;
        let mut connection = acquire_database_connection(&self.state.database).await?;
        open_profile_terminal_tab::execute(
            open_profile_terminal_tab::OpenProfileTerminalTab {
                profile_id,
                session,
                insert_after,
            },
            &mut connection,
            &self.state.local_machine,
            self.state.remote_hosts.configured(),
        )
        .await
        .map_err(open_status)?;
        self.state
            .committed_changes
            .publish(CommittedChange::ProjectTerminalTabs);
        Ok(Response::new(OpenProfileTerminalTabResponse {}))
    }

    async fn close_profile_terminal_tabs(
        &self,
        request: Request<CloseProfileTerminalTabsRequest>,
    ) -> Result<Response<CloseProfileTerminalTabsResponse>, Status> {
        let request = request.into_inner();
        let profile_id = decode_profile_id(request.profile_id)?;
        let sessions = decode_host_sessions(request.sessions, "sessions")?;
        let mut connection = acquire_database_connection(&self.state.database).await?;
        close_profile_terminal_tabs::execute(
            close_profile_terminal_tabs::CloseProfileTerminalTabs {
                profile_id,
                sessions,
            },
            &mut connection,
            &self.state.local_machine,
        )
        .await
        .map_err(close_status)?;
        self.state
            .committed_changes
            .publish(CommittedChange::ProjectTerminalTabs);
        Ok(Response::new(CloseProfileTerminalTabsResponse {}))
    }

    async fn reorder_project_terminal_tabs(
        &self,
        request: Request<ReorderProjectTerminalTabsRequest>,
    ) -> Result<Response<ReorderProjectTerminalTabsResponse>, Status> {
        let request = request.into_inner();
        let project_id =
            ProjectId::try_new(request.project_id).map_err(|_| invalid_argument("project_id"))?;
        let reorder = ProjectTerminalTabsReorder::try_new(
            decode_host_sessions(request.sessions_observed, "sessions_observed")?,
            decode_host_sessions(request.sessions, "sessions")?,
        )
        .map_err(|_| invalid_argument("sessions"))?;
        let mut connection = acquire_database_connection(&self.state.database).await?;
        reorder_project_terminal_tabs::execute(
            reorder_project_terminal_tabs::ReorderProjectTerminalTabs {
                project_id,
                reorder,
            },
            &mut connection,
            &self.state.local_machine,
        )
        .await
        .map_err(reorder_status)?;
        self.state
            .committed_changes
            .publish(CommittedChange::ProjectTerminalTabs);
        Ok(Response::new(ReorderProjectTerminalTabsResponse {}))
    }
}

fn decode_host_sessions(
    sessions: Vec<HostSessionName>,
    field: &'static str,
) -> Result<Vec<HostSession>, Status> {
    sessions
        .into_iter()
        .map(HostSession::try_from)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| invalid_argument(field))
}

async fn load_tabs(state: &AppState, profile_id: ProfileId) -> Result<ProfileTerminalTabs, Status> {
    let mut connection = acquire_database_connection(&state.database).await?;
    get_profile_terminal_tabs::execute(
        get_profile_terminal_tabs::GetProfileTerminalTabs { profile_id },
        &mut connection,
        &state.local_machine,
    )
    .await
    .map_err(get_status)
}

fn encode_tabs(tabs: &ProfileTerminalTabs) -> WatchProfileTerminalTabsResponse {
    WatchProfileTerminalTabsResponse {
        unchanged: false,
        tabs: Some(tabs.into()),
    }
}

fn get_status(error: GetProfileTerminalTabsError) -> Status {
    match error {
        GetProfileTerminalTabsError::ProfileNotFound(profile_id) => profile_not_found(profile_id),
        GetProfileTerminalTabsError::Unexpected(error) => logged_status(
            "loading profile terminal tabs failed",
            &error,
            Code::Internal,
            "profile terminal tabs could not be loaded",
            error_detail(ErrorReason::Unexpected),
        ),
    }
}

fn open_status(error: OpenProfileTerminalTabError) -> Status {
    match error {
        OpenProfileTerminalTabError::ProfileNotFound(profile_id) => profile_not_found(profile_id),
        OpenProfileTerminalTabError::SessionNotManaged {
            profile_id,
            session,
        } => status(
            Code::FailedPrecondition,
            "terminal session is not managed by the profile",
            ErrorDetail {
                profile_id: Some(*profile_id.as_ref()),
                session_name: Some(session.name().to_string()),
                ..error_detail(ErrorReason::ProfileTerminalSessionNotManaged)
            },
        ),
        OpenProfileTerminalTabError::UnknownHost(_) => invalid_argument("host"),
        OpenProfileTerminalTabError::Capacity(profile_id) => status(
            Code::ResourceExhausted,
            "profile terminal tabs are at capacity",
            ErrorDetail {
                profile_id: Some(*profile_id.as_ref()),
                ..error_detail(ErrorReason::ProfileTerminalCapacityReached)
            },
        ),
        OpenProfileTerminalTabError::Unexpected(error) => logged_status(
            "opening profile terminal tab failed",
            &error,
            Code::Internal,
            "profile terminal tab could not be opened",
            error_detail(ErrorReason::Unexpected),
        ),
    }
}

fn close_status(error: CloseProfileTerminalTabsError) -> Status {
    match error {
        CloseProfileTerminalTabsError::ProfileNotFound(profile_id) => profile_not_found(profile_id),
        CloseProfileTerminalTabsError::Unexpected(error) => logged_status(
            "closing profile terminal tabs failed",
            &error,
            Code::Internal,
            "profile terminal tabs could not be closed",
            error_detail(ErrorReason::Unexpected),
        ),
    }
}

fn reorder_status(error: ReorderProjectTerminalTabsError) -> Status {
    match error {
        ReorderProjectTerminalTabsError::ProjectNotFound(project_id) => status(
            Code::NotFound,
            "project was not found",
            ErrorDetail {
                project_id: Some(project_id.into_inner()),
                ..error_detail(ErrorReason::ProjectNotFound)
            },
        ),
        ReorderProjectTerminalTabsError::Conflict => status(
            Code::Aborted,
            "project terminal tabs changed",
            error_detail(ErrorReason::ProjectTerminalTabOrderConflict),
        ),
        ReorderProjectTerminalTabsError::Unexpected(error) => logged_status(
            "reordering project terminal tabs failed",
            &error,
            Code::Internal,
            "project terminal tabs could not be reordered",
            error_detail(ErrorReason::Unexpected),
        ),
    }
}
