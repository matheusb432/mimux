use mimux_client::{MimuxClient, host_request};
use mimux_models::{HostSession, ProjectId, SessionName, terminal_activity::TerminalTool};
use mimux_wire::{pb::EnsureTerminalToolSessionRequest, terminal_activity::encode_tool};
use tonic::Status;

/// A project's tab for a tool, named absolutely, which the server found or just started.
pub(in crate::views::terminal) struct EnsuredToolTab {
    pub session: HostSession,
    pub created: bool,
}

/// Finds or starts `project`'s tab for `tool` on the machine `shown` runs on, with the tool in
/// front unless another program is there.
pub(in crate::views::terminal) async fn ensure_terminal_tool_session(
    client: &MimuxClient,
    shown: &HostSession,
    project: &ProjectId,
    tool: TerminalTool,
) -> Result<EnsuredToolTab, Status> {
    let gateway = client.gateway_machine();
    let host = gateway.relative_host(shown.host());
    let ensured = client
        .terminal_sessions()
        .ensure_terminal_tool_session(host_request(EnsureTerminalToolSessionRequest {
            host: host.as_ref().map(ToString::to_string),
            project_id: project.to_string(),
            tool: encode_tool(tool).into(),
        }))
        .await?
        .into_inner();
    let name = SessionName::try_new(ensured.session_name).map_err(|_| {
        Status::data_loss("the server named the tool's tab in a form this page can't read")
    })?;
    let relative = match host {
        Some(host) => HostSession::remote(host, name),
        None => HostSession::local(name),
    };
    Ok(EnsuredToolTab {
        session: gateway.absolute_session(relative),
        created: ensured.created,
    })
}
