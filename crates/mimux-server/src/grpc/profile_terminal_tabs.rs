use std::pin::Pin;

use futures_util::{Stream, StreamExt as _, stream};
use mimux_application::profile_terminal_tabs::{
    close_profile_terminal_tabs::{self, CloseProfileTerminalTabsError},
    get_profile_terminal_tabs::{self, GetProfileTerminalTabsError},
    open_profile_terminal_tab::{self, OpenProfileTerminalTabError},
};
use mimux_models::{ProfileId, ProfileTerminalTabs, SessionName};
use mimux_wire::v1::{
    CloseProfileTerminalTabsRequest, CloseProfileTerminalTabsResponse, ErrorDetail, ErrorReason,
    OpenProfileTerminalTabRequest, OpenProfileTerminalTabResponse, WatchProfileTerminalTabsRequest,
    WatchProfileTerminalTabsResponse,
    profile_terminal_tab_service_server::ProfileTerminalTabService,
};
use tonic::{Code, Request, Response, Status};

use crate::{
    grpc::{
        acquire_database_connection, decode_profile_id, error_detail, invalid_argument,
        logged_status, profile_not_found, status,
    },
    state::{AppState, ProfileTerminalTabChange},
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

type TabStream =
    Pin<Box<dyn Stream<Item = Result<WatchProfileTerminalTabsResponse, Status>> + Send + 'static>>;

#[tonic::async_trait]
impl ProfileTerminalTabService for ProfileTerminalTabApi {
    type WatchProfileTerminalTabsStream = TabStream;

    async fn watch_profile_terminal_tabs(
        &self,
        request: Request<WatchProfileTerminalTabsRequest>,
    ) -> Result<Response<Self::WatchProfileTerminalTabsStream>, Status> {
        let profile_id = decode_profile_id(request.into_inner().profile_id)?;
        let receiver = self.state.profile_terminal_tab_changes.subscribe();
        let initial = load_tabs(&self.state, profile_id).await?;
        let initial = stream::once(async move { Ok(encode_tabs(&initial)) });
        let changes = stream::unfold(
            (receiver, self.state.clone()),
            move |(mut receiver, state)| async move {
                loop {
                    match receiver.recv().await {
                        Ok(ProfileTerminalTabChange::Profile(changed_profile_id))
                            if changed_profile_id != profile_id =>
                        {
                            continue;
                        }
                        Ok(
                            ProfileTerminalTabChange::Profile(_) | ProfileTerminalTabChange::All,
                        )
                        | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => return None,
                    }

                    let update = load_tabs(&state, profile_id)
                        .await
                        .map(|tabs| encode_tabs(&tabs));
                    return Some((update, (receiver, state)));
                }
            },
        );
        Ok(Response::new(Box::pin(initial.chain(changes))))
    }

    async fn open_profile_terminal_tab(
        &self,
        request: Request<OpenProfileTerminalTabRequest>,
    ) -> Result<Response<OpenProfileTerminalTabResponse>, Status> {
        let request = request.into_inner();
        let profile_id = decode_profile_id(request.profile_id)?;
        let session_name = decode_session_name(request.session_name, "session_name")?;
        let mut connection = acquire_database_connection(&self.state.database).await?;
        open_profile_terminal_tab::execute(
            open_profile_terminal_tab::OpenProfileTerminalTab {
                profile_id,
                session_name,
            },
            &mut connection,
        )
        .await
        .map_err(open_status)?;
        self.state
            .profile_terminal_tab_changes
            .notify_profile(profile_id);
        Ok(Response::new(OpenProfileTerminalTabResponse {}))
    }

    async fn close_profile_terminal_tabs(
        &self,
        request: Request<CloseProfileTerminalTabsRequest>,
    ) -> Result<Response<CloseProfileTerminalTabsResponse>, Status> {
        let request = request.into_inner();
        let profile_id = decode_profile_id(request.profile_id)?;
        let session_names = request
            .session_names
            .into_iter()
            .map(|session_name| decode_session_name(session_name, "session_names"))
            .collect::<Result<Vec<_>, _>>()?;
        let mut connection = acquire_database_connection(&self.state.database).await?;
        close_profile_terminal_tabs::execute(
            close_profile_terminal_tabs::CloseProfileTerminalTabs {
                profile_id,
                session_names,
            },
            &mut connection,
        )
        .await
        .map_err(close_status)?;
        self.state
            .profile_terminal_tab_changes
            .notify_profile(profile_id);
        Ok(Response::new(CloseProfileTerminalTabsResponse {}))
    }
}

async fn load_tabs(state: &AppState, profile_id: ProfileId) -> Result<ProfileTerminalTabs, Status> {
    let mut connection = acquire_database_connection(&state.database).await?;
    get_profile_terminal_tabs::execute(
        get_profile_terminal_tabs::GetProfileTerminalTabs { profile_id },
        &mut connection,
    )
    .await
    .map_err(get_status)
}

fn encode_tabs(tabs: &ProfileTerminalTabs) -> WatchProfileTerminalTabsResponse {
    WatchProfileTerminalTabsResponse {
        tabs: Some(tabs.into()),
    }
}

fn decode_session_name(value: String, field: &'static str) -> Result<SessionName, Status> {
    SessionName::try_new(value).map_err(|_| invalid_argument(field))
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
            session_name,
        } => status(
            Code::FailedPrecondition,
            "terminal session is not managed by the profile",
            ErrorDetail {
                profile_id: Some(*profile_id.as_ref()),
                session_name: Some(session_name.to_string()),
                ..error_detail(ErrorReason::ProfileTerminalSessionNotManaged)
            },
        ),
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
