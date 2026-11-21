//! Starts an agent on tasks: `pwf session` with pwf's defaults, typed into a new session of the
//! tasks' project on the machine of the workspace context that asked.

use mimux_client::{MimuxClient, host_request};
use mimux_models::{
    HostSession, ProjectId,
    agents::{AgentTaskId, AgentTaskIds},
    task_session::{TaskSession, TaskSessionChoices, TaskSessionTasks},
};
use mimux_wire::pb::{RunTerminalCommandRequest, run_terminal_command_request::Target};
use pwf_models::task::TaskId;
use tonic::Status;

/// The tasks as one `pwf session` takes them, in the order given; `None` when pwf could not take
/// them together, such as tasks of several projects.
pub(crate) fn session_tasks(tasks: &[TaskId]) -> Option<TaskSessionTasks> {
    let ids = tasks
        .iter()
        .map(|task| AgentTaskId::try_new(task.to_string()).ok())
        .collect::<Option<Vec<_>>>()?;
    TaskSessionTasks::try_new(AgentTaskIds::try_new(ids).ok()?).ok()
}

/// The `pwf session` command line that claims `tasks` and starts pwf's default agent on them.
pub(crate) fn session_command(tasks: &TaskSessionTasks) -> String {
    TaskSession {
        tasks: tasks.clone(),
        choices: TaskSessionChoices::default(),
    }
    .shell_line()
}

/// Starts the session and names it absolutely.
pub(crate) async fn start_session(
    client: &MimuxClient,
    context: &HostSession,
    project: &ProjectId,
    tasks: &TaskSessionTasks,
) -> Result<HostSession, Status> {
    let gateway = client.gateway_machine();
    let host = gateway.relative_host(context.host());
    let ran = client
        .terminal_sessions()
        .run_terminal_command(host_request(RunTerminalCommandRequest {
            host: host.as_ref().map(ToString::to_string),
            target: Some(Target::ProjectId(project.to_string())),
            directory: None,
            command: session_command(tasks),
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

    fn tasks(ids: &[&str]) -> Option<TaskSessionTasks> {
        let ids: Vec<TaskId> = ids.iter().map(|id| TaskId::try_new(*id).unwrap()).collect();
        session_tasks(&ids)
    }

    #[test]
    fn the_command_claims_the_task_and_skips_pwfs_confirmation() {
        assert_eq!(
            tasks(&["MUX-0496"])
                .as_ref()
                .map(session_command)
                .as_deref(),
            Some("pwf session MUX-0496 -y")
        );
    }

    #[test]
    fn several_tasks_go_to_pwf_as_one_comma_separated_word_in_the_order_given() {
        assert_eq!(
            tasks(&["MUX-0501", "MUX-0496"])
                .as_ref()
                .map(session_command)
                .as_deref(),
            Some("pwf session MUX-0501,MUX-0496 -y")
        );
    }

    #[test]
    fn tasks_of_several_projects_make_no_session() {
        assert_eq!(tasks(&["MUX-0496", "PWF-0012"]), None);
    }
}
