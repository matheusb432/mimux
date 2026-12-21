//! The terminal the sample agents' answers go to, which stands in for the panes they would run in.

use mimux_application::ports::AgentInputClient;
use mimux_models::{
    SessionName,
    agents::{AgentDialogScreen, AgentInput, AgentResumeCommand},
    terminal_activity::TerminalPaneId,
};

use crate::cli::ServeIsolation;

/// Takes every answer, so the sample agent it is for moves on as an agent that read it would.
/// [`Self::for_server`] is its one constructor, so only the demo's server holds one.
#[derive(Clone, Debug)]
pub(crate) struct SampleAgentTerminal(());

impl SampleAgentTerminal {
    pub(crate) fn for_server(isolation: ServeIsolation) -> Option<Self> {
        (isolation == ServeIsolation::Demo).then_some(Self(()))
    }
}

impl AgentInputClient for SampleAgentTerminal {
    fn send_agent_input(
        &self,
        _pane: TerminalPaneId,
        _input: AgentInput,
    ) -> impl Future<Output = anyhow::Result<()>> + Send {
        std::future::ready(Ok(()))
    }

    /// A blank screen, which counts as showing a permission dialog.
    fn read_agent_screen(
        &self,
        _pane: TerminalPaneId,
    ) -> impl Future<Output = anyhow::Result<AgentDialogScreen>> + Send {
        std::future::ready(Ok(AgentDialogScreen::from_pane_text("")))
    }

    fn send_resume_command(
        &self,
        _session: &SessionName,
        _command: &AgentResumeCommand,
    ) -> impl Future<Output = anyhow::Result<()>> + Send {
        std::future::ready(Err(anyhow::anyhow!(
            "the demo has no multiplexer to resume agents in"
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_demos_server_answers_sample_agents() {
        assert!(SampleAgentTerminal::for_server(ServeIsolation::Demo).is_some());
        for isolation in [ServeIsolation::Installed, ServeIsolation::Hermetic] {
            assert!(
                SampleAgentTerminal::for_server(isolation).is_none(),
                "{isolation:?}"
            );
        }
    }
}
