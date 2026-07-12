//! Null adapters for hermetic mode: the ports a real multiplexer/manifest
//! binary would back, with the backend absent. Terminal opens still work —
//! the plain login-shell path needs no multiplexer.

use application::{
    ports::{Mux, RepoSource, ShellClient, ShellSession},
    terminal::open::TerminalPlan,
};
use domain::repos::Repo;

/// [`Mux`] with no multiplexer: no live sessions, ever.
#[derive(Debug, Clone)]
pub struct NullMux;

impl Mux for NullMux {
    fn list_sessions(&self) -> Vec<String> {
        Vec::new()
    }
}

/// [`RepoSource`] with no manifest binary: no repos.
#[derive(Debug, Clone)]
pub struct NullRepos;

impl RepoSource for NullRepos {
    fn list_repos(&self) -> Vec<Repo> {
        Vec::new()
    }
}

/// [`ShellClient`] with no multiplexer: plain login shells open normally;
/// attach plans are unreachable (resolution never plans an attach when
/// `live_sessions` is empty) and fail loudly if ever constructed.
#[derive(Debug, Clone)]
pub struct NullShellClient;

impl ShellClient for NullShellClient {
    fn live_sessions(&self) -> Vec<String> {
        Vec::new()
    }

    fn open(&self, plan: &TerminalPlan) -> anyhow::Result<Box<dyn ShellSession>> {
        match plan {
            TerminalPlan::AttachSession(name) => anyhow::bail!(
                "hermetic mode has no multiplexer to attach '{}'",
                name.as_ref()
            ),
            TerminalPlan::OpenShell { cwd } => {
                Ok(Box::new(crate::pty::PtyProcess::spawn_default_shell(cwd)?))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn null_adapters_list_nothing() {
        assert!(NullMux.list_sessions().is_empty());
        assert!(NullRepos.list_repos().is_empty());
        assert!(NullShellClient.live_sessions().is_empty());
    }

    #[test]
    fn attach_plan_fails_loud() {
        let name = domain::terminal::SessionName::try_new("work".to_string()).unwrap();
        match NullShellClient.open(&TerminalPlan::AttachSession(name)) {
            Ok(_) => panic!("expected error"),
            Err(e) => assert!(e.to_string().contains("no multiplexer")),
        }
    }
}
