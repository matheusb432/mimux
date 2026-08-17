//! Null adapters for hermetic mode.

use mimux_application::ports::{
    ProjectClient, ProjectClientError, TerminalClient, TerminalClientError, TerminalSession,
};

/// [`ProjectClient`] with no project source: no projects.
#[derive(Debug, Clone)]
pub struct NullProjectClient;

impl ProjectClient for NullProjectClient {
    async fn list_projects(&self) -> Result<Vec<mimux_models::Project>, ProjectClientError> {
        Ok(Vec::new())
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
        assert!(NullProjectClient.list_projects().await.unwrap().is_empty());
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
