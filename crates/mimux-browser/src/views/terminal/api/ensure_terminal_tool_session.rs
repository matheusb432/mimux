use mimux_client::{MimuxClient, host_request};
use mimux_models::{HostSession, terminal_activity::TerminalTool};
use mimux_wire::{pb::EnsureTerminalToolSessionRequest, terminal_activity::encode_tool};
use tonic::Status;

/// Finds or starts `session`'s companion for `tool` on the machine that runs `session`, with the
/// tool in front unless another program is there.
pub(in crate::views::terminal) async fn ensure_terminal_tool_session(
    client: &MimuxClient,
    session: &HostSession,
    tool: TerminalTool,
) -> Result<(), Status> {
    let host = client.gateway_machine().relative_host(session.host());
    client
        .terminal_sessions()
        .ensure_terminal_tool_session(host_request(EnsureTerminalToolSessionRequest {
            host: host.as_ref().map(ToString::to_string),
            session_name: session.name().to_string(),
            tool: encode_tool(tool).into(),
        }))
        .await?;
    Ok(())
}
