use clap::error::{ContextKind, ContextValue, ErrorKind};

/// The server was unreachable or never answered a read, so it wrote nothing.
pub const EXIT_SERVER_UNREACHABLE: i32 = 69;
/// The server never answered a mutation, so it may or may not have been applied.
pub const EXIT_OUTCOME_UNKNOWN: i32 = 75;

#[derive(Debug, thiserror::Error)]
#[error(
    "{detail}; the server wrote nothing.\nRun `{}` to identify the cause and recovery action.",
    crate::command::DOCTOR_COMMAND
)]
pub(crate) struct ServerUnreachable {
    detail: String,
}

impl ServerUnreachable {
    pub(crate) fn new(detail: impl Into<String>) -> Self {
        Self {
            detail: detail.into(),
        }
    }
}

#[derive(Debug, thiserror::Error)]
#[error("{detail}; the change may or may not have been applied.\n{recovery}")]
pub(crate) struct OutcomeUnknown {
    detail: String,
    recovery: String,
}

impl OutcomeUnknown {
    fn new(cause: &str, request_id: Option<&pwf_client::change::RequestId>) -> Self {
        Self {
            detail: format!("pwf-server did not answer ({cause})"),
            recovery: request_id.map_or_else(
                || "Inspect the current state before retrying.".to_string(),
                |id| {
                    format!(
                        "Rerun the same command with `--request-id {id}` to apply it at most once."
                    )
                },
            ),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("project not found: {input}")]
    ProjectNotFound {
        input: String,
        suggestion: Option<String>,
        /// Eligible projects as `ID (title)`.
        choices: Vec<String>,
    },
    #[error(transparent)]
    Runtime(#[from] anyhow::Error),
}

impl Error {
    pub(crate) fn exit(self, command: &mut clap::Command) -> ! {
        let (error, exit_code) = match self {
            Self::ProjectNotFound {
                input,
                suggestion,
                choices,
            } => {
                let usage = command.render_usage();
                let mut error = clap::Error::new(ErrorKind::InvalidValue).with_cmd(command);
                let argument = command
                    .get_arguments()
                    .find(|arg| arg.get_id() == "project");
                let argument =
                    argument.map_or_else(|| "<PROJECT>".to_string(), ToString::to_string);
                error.insert(ContextKind::InvalidArg, ContextValue::String(argument));
                error.insert(ContextKind::InvalidValue, ContextValue::String(input));
                error.insert(ContextKind::ValidValue, ContextValue::Strings(choices));
                if let Some(suggestion) = suggestion {
                    error.insert(
                        ContextKind::SuggestedValue,
                        ContextValue::String(suggestion),
                    );
                }
                error.insert(ContextKind::Usage, ContextValue::StyledStr(usage));
                (error, 2)
            }
            Self::Runtime(error) if error.is::<crate::task::session::SessionTaskIdsMissing>() => {
                let mut error =
                    clap::Error::new(ErrorKind::MissingRequiredArgument).with_cmd(command);
                error.insert(
                    ContextKind::InvalidArg,
                    ContextValue::Strings(vec!["<IDS>".to_string()]),
                );
                error.insert(
                    ContextKind::Usage,
                    ContextValue::StyledStr(command.render_usage()),
                );
                (error, 2)
            }
            Self::Runtime(error) => {
                let exit_code = runtime_exit_code(&error);
                (
                    command.error(ErrorKind::Io, format!("{error:#}")),
                    exit_code,
                )
            }
        };
        let _ = error.print();
        std::process::exit(exit_code);
    }
}

fn runtime_exit_code(error: &anyhow::Error) -> i32 {
    if error
        .chain()
        .any(<dyn std::error::Error>::is::<OutcomeUnknown>)
    {
        EXIT_OUTCOME_UNKNOWN
    } else if error
        .chain()
        .any(<dyn std::error::Error>::is::<ServerUnreachable>)
    {
        EXIT_SERVER_UNREACHABLE
    } else {
        1
    }
}

pub(crate) fn rpc_error(error: pwf_client::ClientError) -> anyhow::Error {
    match error {
        pwf_client::ClientError::Rpc(status) => anyhow::anyhow!(status.message().to_string()),
        pwf_client::ClientError::Unanswered(status) => anyhow::Error::new(ServerUnreachable::new(
            format!("pwf-server did not answer ({})", status.message()),
        )),
        pwf_client::ClientError::OutcomeUnknown { status, request_id } => {
            anyhow::Error::new(OutcomeUnknown::new(status.message(), request_id.as_ref()))
        }
        pwf_client::ClientError::InvalidTaskResponse(error) => anyhow::Error::new(error),
        pwf_client::ClientError::InvalidTaskInspectionResponse(error) => anyhow::Error::new(error),
        pwf_client::ClientError::InvalidTaskDagResponse(error) => anyhow::Error::new(error),
        pwf_client::ClientError::InvalidTaskChangeResponse(error) => anyhow::Error::new(error),
    }
}

impl From<pwf_client::ClientError> for Error {
    fn from(error: pwf_client::ClientError) -> Self {
        Self::Runtime(rpc_error(error))
    }
}

#[cfg(test)]
mod tests {
    use pwf_client::{ClientError, Status, change::RequestId};

    use super::{EXIT_OUTCOME_UNKNOWN, EXIT_SERVER_UNREACHABLE, rpc_error, runtime_exit_code};

    #[test]
    fn unanswered_requests_select_distinct_exit_statuses_and_recovery() {
        let unanswered = rpc_error(ClientError::Unanswered(Status::unavailable("reset")));
        let unknown = rpc_error(ClientError::OutcomeUnknown {
            status: Status::unavailable("reset"),
            request_id: Some(RequestId::try_new("retry-7").unwrap()),
        });
        let rejected = rpc_error(ClientError::Rpc(Status::failed_precondition("closed")));

        assert_eq!(runtime_exit_code(&unanswered), EXIT_SERVER_UNREACHABLE);
        assert!(unanswered.to_string().contains("the server wrote nothing"));
        assert_eq!(runtime_exit_code(&unknown), EXIT_OUTCOME_UNKNOWN);
        assert!(
            unknown
                .to_string()
                .contains("may or may not have been applied")
        );
        assert!(unknown.to_string().contains("--request-id retry-7"));
        assert_eq!(
            runtime_exit_code(&unknown.context("adding a task")),
            EXIT_OUTCOME_UNKNOWN
        );
        assert_eq!(runtime_exit_code(&rejected), 1);
    }
}
