//! Null adapters for hermetic mode: the ports a real multiplexer/project client
//! binary would back, with the backend absent. Terminal opens still work —
//! the plain login-shell path needs no multiplexer.

use mimux_application::ports::{
    ProjectClient, ProjectClientError, TerminalClient, TerminalClientError, TerminalSession,
    TerminalTarget,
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
    fn live_sessions(&self) -> Vec<mimux_models::SessionName> {
        Vec::new()
    }

    fn open(
        &self,
        target: &TerminalTarget,
    ) -> Result<Box<dyn TerminalSession>, TerminalClientError> {
        let session = match target {
            TerminalTarget::Attach(name) => {
                return Err(TerminalClientError::Open {
                    message: format!(
                        "hermetic mode has no multiplexer to attach '{}'",
                        name.as_ref()
                    ),
                });
            }
            TerminalTarget::LoginShell { cwd } => crate::pty::PtyProcess::spawn_default_shell(cwd),
        }
        .map_err(|error| TerminalClientError::Open {
            message: error.to_string(),
        })?;
        Ok(Box::new(session))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn null_adapters_list_nothing() {
        assert!(NullProjectClient.list_projects().await.unwrap().is_empty());
        assert!(NullTerminalClient.live_sessions().is_empty());
    }

    #[test]
    fn attach_plan_fails_loud() {
        let name = mimux_models::terminal::SessionName::try_new("work".to_string()).unwrap();
        match NullTerminalClient.open(&TerminalTarget::Attach(name)) {
            Ok(_) => panic!("expected error"),
            Err(e) => assert!(e.to_string().contains("no multiplexer")),
        }
    }
}
