use mimux_client::{MimuxClient, host_request};
use mimux_i18n::{Locale, create_project_terminal_session_error_message};
use mimux_models::{ProjectId, RemoteHost, SessionName};
use mimux_wire::pb::CreateProjectTerminalSessionsRequest;

use crate::shared::{device_time::device_time, grpc::RequestError};

/// Creates the project's sessions on `host`, through its own Mimux unless the app calls it.
pub(in crate::views::terminal) async fn create_project_terminal_sessions(
    grpc_client: &MimuxClient,
    project_id: &ProjectId,
    host: Option<&RemoteHost>,
    session_names: &[SessionName],
) -> Result<(), RequestError> {
    let host = grpc_client.gateway_machine().relative_host(host);
    grpc_client
        .projects()
        .create_project_terminal_sessions(host_request(CreateProjectTerminalSessionsRequest {
            project_id: project_id.to_string(),
            session_names: session_names.iter().map(ToString::to_string).collect(),
            host: host.as_ref().map(ToString::to_string),
        }))
        .await?;
    Ok(())
}

/// Says in `locale` why creating the sessions failed: why the host does not answer, or to try
/// again.
pub(in crate::views::terminal) fn creation_failure_message(
    locale: Locale,
    error: &RequestError,
) -> String {
    let detail = match error {
        RequestError::Api { detail } => Some(detail.as_ref()),
        _ => None,
    };
    create_project_terminal_session_error_message(locale, detail, device_time(locale))
}
