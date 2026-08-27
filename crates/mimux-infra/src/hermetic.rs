//! Null adapters for hermetic mode.

use mimux_application::ports::{
    ProjectMuxClient, ProjectMuxClientError, TerminalClient, TerminalClientError, TerminalSession,
};

/// Project-scoped tmux capability with no multiplexer.
#[derive(Debug, Clone)]
pub struct NullProjectMuxClient;

impl ProjectMuxClient for NullProjectMuxClient {
    fn session_names(
        &self,
    ) -> impl Future<Output = Result<Vec<mimux_models::SessionName>, ProjectMuxClientError>> {
        std::future::ready(Ok(Vec::new()))
    }

    fn create_session(
        &self,
        _session_name: &mimux_models::SessionName,
        _directory: &mimux_models::ProjectPath,
    ) -> impl Future<Output = Result<(), ProjectMuxClientError>> {
        std::future::ready(Err(ProjectMuxClientError::Creation {
            message: "hermetic mode cannot create tmux sessions".to_owned(),
        }))
    }
}

/// Terminal capability with no multiplexer.
#[derive(Debug, Clone)]
pub struct NullTerminalClient;

impl TerminalClient for NullTerminalClient {
    fn session_exists(
        &self,
        _name: &mimux_models::SessionName,
    ) -> Result<bool, TerminalClientError> {
        Err(TerminalClientError::InspectSession {
            message: "hermetic mode has no tmux session discovery".to_owned(),
        })
    }

    fn open(
        &self,
        name: &mimux_models::SessionName,
    ) -> Result<Box<dyn TerminalSession>, TerminalClientError> {
        Err(TerminalClientError::AttachSession {
            message: format!(
                "hermetic mode cannot attach tmux session '{}'",
                name.as_ref()
            ),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn null_adapters_list_nothing() {
        assert!(
            NullProjectMuxClient
                .session_names()
                .await
                .unwrap()
                .is_empty()
        );
        let name = mimux_models::terminal::SessionName::try_new("work".to_string()).unwrap();
        assert!(NullTerminalClient.session_exists(&name).is_err());
    }

    #[test]
    fn attach_plan_fails_loud() {
        let name = mimux_models::terminal::SessionName::try_new("work".to_string()).unwrap();
        match NullTerminalClient.open(&name) {
            Ok(_) => panic!("expected error"),
            Err(e) => assert!(e.to_string().contains("cannot attach")),
        }
    }
}
