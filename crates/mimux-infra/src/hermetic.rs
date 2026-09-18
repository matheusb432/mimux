//! Null adapters for hermetic mode.

use mimux_application::ports::{
    AutostartManager, AutostartManagerError, MuxClient, MuxClientError, TerminalClient,
    TerminalClientError, TerminalSession, TerminalTarget,
};
use mimux_models::terminal::dimensions::TerminalDimensions;

/// Project-scoped tmux capability with no multiplexer.
#[derive(Debug, Clone)]
pub struct NullMuxClient;

#[derive(Clone, Copy, Debug)]
pub struct NullAutostartManager;

impl AutostartManager for NullAutostartManager {
    fn set_enabled(
        &self,
        _enabled: bool,
    ) -> impl Future<Output = Result<(), AutostartManagerError>> {
        std::future::ready(Ok(()))
    }
}

impl MuxClient for NullMuxClient {
    fn session_names(
        &self,
    ) -> impl Future<Output = Result<Vec<mimux_models::SessionName>, MuxClientError>> {
        std::future::ready(Ok(Vec::new()))
    }

    fn create_session(
        &self,
        _session_name: &mimux_models::SessionName,
        _directory: &mimux_models::ProjectPath,
    ) -> impl Future<Output = Result<(), MuxClientError>> {
        std::future::ready(Err(MuxClientError::Creation {
            message: "hermetic mode cannot create tmux sessions".to_owned(),
        }))
    }
}

/// Terminal capability with no multiplexer.
#[derive(Debug, Clone)]
pub struct NullTerminalClient;

impl TerminalClient for NullTerminalClient {
    fn delete(
        &self,
        _session_name: &mimux_models::SessionName,
    ) -> Result<bool, TerminalClientError> {
        Ok(false)
    }

    fn session_names(&self) -> Result<Vec<mimux_models::SessionName>, TerminalClientError> {
        Ok(Vec::new())
    }

    fn target_exists(&self, _target: &TerminalTarget) -> Result<bool, TerminalClientError> {
        Err(TerminalClientError::Inspection(anyhow::anyhow!(
            "hermetic mode has no terminal target discovery"
        )))
    }

    fn open(
        &self,
        target: &TerminalTarget,
        _dimensions: TerminalDimensions,
    ) -> Result<Box<dyn TerminalSession>, TerminalClientError> {
        Err(TerminalClientError::Open(anyhow::anyhow!(
            "hermetic mode cannot open terminal target '{}'",
            target.session_name().as_ref()
        )))
    }

    fn create(&self, target: &TerminalTarget) -> Result<(), TerminalClientError> {
        Err(TerminalClientError::Creation(anyhow::anyhow!(
            "hermetic mode cannot create terminal target '{}'",
            target.session_name().as_ref()
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn null_adapters_list_nothing() {
        assert!(NullMuxClient.session_names().await.unwrap().is_empty());
        let name = mimux_models::terminal::SessionName::try_new("work".to_string()).unwrap();
        let target = TerminalTarget::MultiplexerSession { session_name: name };
        assert!(NullTerminalClient.target_exists(&target).is_err());
    }

    #[test]
    fn attach_plan_fails_loud() {
        let name = mimux_models::terminal::SessionName::try_new("work".to_string()).unwrap();
        let target = TerminalTarget::MultiplexerSession { session_name: name };
        let error = NullTerminalClient
            .open(&target, TerminalDimensions::default())
            .err()
            .unwrap();
        assert!(error.to_string().contains("failed to open"));
    }
}
