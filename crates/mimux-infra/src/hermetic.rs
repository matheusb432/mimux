//! Null adapters for hermetic mode.

use mimux_application::ports::{
    AutostartManager, AutostartManagerError, ClaudeCredentialsFingerprint, ClaudeUsageClient,
    ClaudeUsageFailure, ClaudeUsageFetchError, TerminalClient, TerminalClientError,
    TerminalSession, TerminalTarget,
};
use mimux_models::{
    ProjectPath, SessionName,
    claude_usage::{ClaudeAccount, UsageWindows},
    terminal::{TerminalVisibility, dimensions::TerminalDimensions},
};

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

/// Usage reading that never reads a login or calls out.
#[derive(Clone, Copy, Debug)]
pub struct NullClaudeUsageClient;

impl ClaudeUsageClient for NullClaudeUsageClient {
    fn fetch_usage(
        &self,
        _account: &ClaudeAccount,
    ) -> impl Future<Output = Result<UsageWindows, ClaudeUsageFetchError>> {
        std::future::ready(Err(ClaudeUsageFetchError {
            failure: ClaudeUsageFailure::Failed,
            detail: anyhow::anyhow!("hermetic mode reads no Claude usage"),
        }))
    }

    fn credentials_fingerprint(
        &self,
        _account: &ClaudeAccount,
    ) -> impl Future<Output = Option<ClaudeCredentialsFingerprint>> {
        std::future::ready(None)
    }
}

/// Terminal capability with no multiplexer.
#[derive(Debug, Clone)]
pub struct NullTerminalClient;

impl TerminalClient for NullTerminalClient {
    fn delete(&self, _session_name: &SessionName) -> Result<bool, TerminalClientError> {
        Ok(false)
    }

    fn session_names(&self) -> Result<Vec<SessionName>, TerminalClientError> {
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
        _visibility: TerminalVisibility,
    ) -> Result<Box<dyn TerminalSession>, TerminalClientError> {
        Err(TerminalClientError::Open(anyhow::anyhow!(
            "hermetic mode cannot open terminal target '{}'",
            target.session_name().as_ref()
        )))
    }

    fn create(
        &self,
        session_name: &SessionName,
        _directory: &ProjectPath,
    ) -> Result<(), TerminalClientError> {
        Err(TerminalClientError::Creation(anyhow::anyhow!(
            "hermetic mode cannot create terminal session '{}'",
            session_name.as_ref()
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn null_adapters_list_nothing() {
        assert_eq!(
            NullTerminalClient.session_names().unwrap(),
            Vec::<mimux_models::terminal::SessionName>::new()
        );
        let name = mimux_models::terminal::SessionName::try_new("work".to_string()).unwrap();
        let target = TerminalTarget::MultiplexerSession { session_name: name };
        assert!(NullTerminalClient.target_exists(&target).is_err());
    }

    #[test]
    fn attach_plan_fails_loud() {
        let name = mimux_models::terminal::SessionName::try_new("work".to_string()).unwrap();
        let target = TerminalTarget::MultiplexerSession { session_name: name };
        let error = NullTerminalClient
            .open(
                &target,
                TerminalDimensions::default(),
                TerminalVisibility::Shown,
            )
            .err()
            .unwrap();
        assert!(matches!(error, TerminalClientError::Open(_)));
    }
}
