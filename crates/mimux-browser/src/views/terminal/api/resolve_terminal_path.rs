use mimux_client::{MimuxClient, host_request};
use mimux_models::HostSession;
use mimux_wire::pb::ResolveTerminalPathRequest;

use super::super::terminal_model::terminal_path::{ResolvedTerminalPath, TerminalScreenRow};
use crate::shared::grpc::RequestError;

/// Asks the session's machine for the path-shaped token covering `column` of `row`; `None` when
/// it offers nothing there.
pub(in crate::views::terminal) async fn resolve_terminal_path(
    client: &MimuxClient,
    session: &HostSession,
    row: TerminalScreenRow,
    column: u16,
) -> Result<Option<ResolvedTerminalPath>, RequestError> {
    let session = client.gateway_machine().relative_session(session);
    let response = client
        .terminal_sessions()
        .resolve_terminal_path(host_request(ResolveTerminalPathRequest {
            session_name: session.name().to_string(),
            host: session.host().map(ToString::to_string),
            row_cells: row.cells.into_cells(),
            column: u32::from(column),
            row: u32::from(row.row),
        }))
        .await?
        .into_inner();
    response
        .path
        .map(|path| {
            ResolvedTerminalPath::from_response(path).ok_or_else(RequestError::invalid_response)
        })
        .transpose()
}
