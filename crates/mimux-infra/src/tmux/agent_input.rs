//! Types an agent's answer into its pane.

use std::time::Duration;

use anyhow::Context as _;
use mimux_application::ports::AgentInputClient;
use mimux_models::{agents::AgentInput, terminal_activity::TerminalPaneId};

use super::{Tmux, activity::run_inspection};
use crate::multiplexer::driver::MultiplexerDriver as _;

const SEND_DURATION_MAX: Duration = Duration::from_secs(2);

/// The tmux client arguments that type `input` into `pane`.
fn send_arguments(pane: TerminalPaneId, input: AgentInput) -> Vec<String> {
    let target = format!("%{}", pane.get());
    let send = |keys: &[&str]| {
        ["send-keys", "-t", target.as_str()]
            .iter()
            .chain(keys)
            .map(|word| (*word).to_owned())
            .collect::<Vec<_>>()
    };
    match input {
        AgentInput::Digit(digit) => send(&[&digit.to_string()]),
        AgentInput::Escape => send(&["Escape"]),
        AgentInput::Line(text) => {
            let mut arguments = send(&["-l", text]);
            arguments.push(";".to_owned());
            arguments.extend(send(&["Enter"]));
            arguments
        }
    }
}

/// Types into panes of the default tmux server.
impl AgentInputClient for Tmux {
    async fn send_agent_input(
        &self,
        pane: TerminalPaneId,
        input: AgentInput,
    ) -> anyhow::Result<()> {
        // Dropping the caller's nested `TMUX` keeps this on the server the agents run on.
        let mut command = tokio::process::Command::from(self.command(None));
        command.args(send_arguments(pane, input));
        let output = run_inspection(command, SEND_DURATION_MAX)
            .await
            .context("running tmux send-keys")?;
        anyhow::ensure!(
            output.status.success(),
            "tmux send-keys failed with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_input_types_its_keys_into_the_pane() {
        let pane = TerminalPaneId::new(12);
        assert_eq!(
            send_arguments(pane, AgentInput::Digit(1)),
            ["send-keys", "-t", "%12", "1"]
        );
        assert_eq!(
            send_arguments(pane, AgentInput::Escape),
            ["send-keys", "-t", "%12", "Escape"]
        );
        assert_eq!(
            send_arguments(pane, AgentInput::Line("continue")),
            [
                "send-keys",
                "-t",
                "%12",
                "-l",
                "continue",
                ";",
                "send-keys",
                "-t",
                "%12",
                "Enter"
            ]
        );
    }
}
