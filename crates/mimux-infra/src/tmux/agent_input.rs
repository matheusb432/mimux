//! Types an agent's answer into its pane.

use std::time::Duration;

use anyhow::Context as _;
use mimux_application::ports::AgentInputClient;
use mimux_models::{
    agents::{AgentInput, AgentKeystroke},
    terminal_activity::TerminalPaneId,
};

use super::{Tmux, activity::run_inspection};
use crate::multiplexer::driver::MultiplexerDriver as _;

const SEND_DURATION_MAX: Duration = Duration::from_secs(2);
/// Claude Code's question dialog misreads keys that arrive together, so each keystroke goes in
/// its own `send-keys` this long after the one before; 50 ms sufficed in a disposable session.
const KEYSTROKE_INTERVAL: Duration = Duration::from_millis(80);

/// The tmux client arguments of each `send-keys` that types `input` into `pane`, in order.
fn send_arguments(pane: TerminalPaneId, input: &AgentInput) -> Vec<Vec<String>> {
    let target = format!("%{}", pane.get());
    let send = |keys: &[&str]| {
        ["send-keys", "-t", target.as_str()]
            .iter()
            .chain(keys)
            .map(|word| (*word).to_owned())
            .collect::<Vec<_>>()
    };
    match input {
        AgentInput::Digit(digit) => vec![send(&[&digit.to_string()])],
        AgentInput::Escape => vec![send(&["Escape"])],
        AgentInput::Line(text) => {
            let mut arguments = send(&["-l", text]);
            arguments.push(";".to_owned());
            arguments.extend(send(&["Enter"]));
            vec![arguments]
        }
        AgentInput::Keystrokes(keystrokes) => keystrokes
            .iter()
            .map(|keystroke| match keystroke {
                AgentKeystroke::Digit(digit) => send(&[&digit.to_string()]),
                AgentKeystroke::Down => send(&["Down"]),
                AgentKeystroke::Enter => send(&["Enter"]),
                AgentKeystroke::Text(text) => {
                    send(&["-l", "--", &escape_trailing_semicolon(text.as_ref())])
                }
            })
            .collect(),
    }
}

/// tmux ends a command at an argument's trailing `;` unless a backslash precedes it, and then
/// keeps the `;` in place of the backslash.
fn escape_trailing_semicolon(text: &str) -> String {
    text.strip_suffix(';')
        .map_or_else(|| text.to_owned(), |head| format!("{head}\\;"))
}

/// Types into panes of the default tmux server.
impl AgentInputClient for Tmux {
    async fn send_agent_input(
        &self,
        pane: TerminalPaneId,
        input: AgentInput,
    ) -> anyhow::Result<()> {
        for (index, arguments) in send_arguments(pane, &input).into_iter().enumerate() {
            if index > 0 {
                tokio::time::sleep(KEYSTROKE_INTERVAL).await;
            }
            // Dropping the caller's nested `TMUX` keeps this on the server the agents run on.
            let mut command = tokio::process::Command::from(self.command(None));
            command.args(arguments);
            let output = run_inspection(command, SEND_DURATION_MAX)
                .await
                .context("running tmux send-keys")?;
            anyhow::ensure!(
                output.status.success(),
                "tmux send-keys failed with {}: {}",
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::agents::AgentFreeAnswer;

    use super::*;

    #[test]
    fn each_input_types_its_keys_into_the_pane() {
        let pane = TerminalPaneId::new(12);
        assert_eq!(
            send_arguments(pane, &AgentInput::Digit(1)),
            [["send-keys", "-t", "%12", "1"]]
        );
        assert_eq!(
            send_arguments(pane, &AgentInput::Escape),
            [["send-keys", "-t", "%12", "Escape"]]
        );
        assert_eq!(
            send_arguments(pane, &AgentInput::Line("continue")),
            [[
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
            ]]
        );
        let free = AgentFreeAnswer::try_new("-Peas;".to_owned()).unwrap();
        assert_eq!(
            send_arguments(
                pane,
                &AgentInput::Keystrokes(vec![
                    AgentKeystroke::Digit(2),
                    AgentKeystroke::Down,
                    AgentKeystroke::Text(free),
                    AgentKeystroke::Enter,
                ])
            ),
            [
                vec!["send-keys", "-t", "%12", "2"],
                vec!["send-keys", "-t", "%12", "Down"],
                vec!["send-keys", "-t", "%12", "-l", "--", r"-Peas\;"],
                vec!["send-keys", "-t", "%12", "Enter"],
            ]
        );
    }
}
