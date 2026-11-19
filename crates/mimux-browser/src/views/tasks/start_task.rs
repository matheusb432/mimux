//! Starts an agent on a task: `pwf session` with pwf's defaults, typed into a new session of the
//! task's project on the machine of the workspace context that asked.

use mimux_client::{MimuxClient, host_request};
use mimux_models::{
    HostSession, ProjectId,
    agents::{AgentTaskId, AgentTaskIds},
    task_session::{TaskSession, TaskSessionChoices, TaskSessionTasks},
};
use mimux_wire::pb::{RunTerminalCommandRequest, run_terminal_command_request::Target};
use pwf_models::task::TaskId;
use tonic::Status;

/// The `pwf session` command line that claims `task` and starts pwf's default agent on it.
pub(crate) fn session_command(task: &TaskId) -> Option<String> {
    let id = AgentTaskId::try_new(task.to_string()).ok()?;
    let tasks = TaskSessionTasks::try_new(AgentTaskIds::try_new(vec![id]).ok()?).ok()?;
    Some(
        TaskSession {
            tasks,
            choices: TaskSessionChoices::default(),
        }
        .shell_line(),
    )
}

/// Starts the session and names it absolutely.
pub(crate) async fn start_task(
    client: &MimuxClient,
    context: &HostSession,
    project: &ProjectId,
    task: &TaskId,
) -> Result<HostSession, Status> {
    let command = session_command(task)
        .ok_or_else(|| Status::invalid_argument("pwf session cannot start this task"))?;
    let gateway = client.gateway_machine();
    let host = gateway.relative_host(context.host());
    let ran = client
        .terminal_sessions()
        .run_terminal_command(host_request(RunTerminalCommandRequest {
            host: host.as_ref().map(ToString::to_string),
            target: Some(Target::ProjectId(project.to_string())),
            directory: None,
            command,
            busy_allowed: false,
            posix_shell_required: true,
            idle_session_name: None,
        }))
        .await?
        .into_inner();
    let name = mimux_models::SessionName::try_new(ran.session_name).map_err(|_| {
        Status::data_loss("the server named the session in a form this page can't read")
    })?;
    let relative = match host {
        Some(host) => HostSession::remote(host, name),
        None => HostSession::local(name),
    };
    Ok(gateway.absolute_session(relative))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_claims_the_task_and_skips_pwfs_confirmation() {
        let task = TaskId::try_new("MUX-0496").unwrap();

        assert_eq!(
            session_command(&task).as_deref(),
            Some("pwf session MUX-0496 -y")
        );
    }
}
