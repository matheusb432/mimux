//! Types an agent's answer into its pane, and the command that resumes a thread into a new
//! session's shell.

use mimux_application::ports::{AgentInputClient, TerminalPaneClient as _};
use mimux_models::{
    SessionName,
    agents::{AgentDialogScreen, AgentInput, AgentKeystroke, AgentResumeCommand},
    terminal_activity::TerminalPaneId,
};

use super::{
    Tmux,
    panes::{escape_trailing_semicolon, send},
};
use crate::multiplexer::KEYSTROKE_INTERVAL;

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

/// The tmux client arguments that type `command` and Enter into the active pane of `session`.
fn resume_arguments(session: &SessionName, command: &AgentResumeCommand) -> Vec<String> {
    let target = format!("={session}:");
    [
        "send-keys",
        "-t",
        &target,
        "-l",
        "--",
        &escape_trailing_semicolon(command.as_str()),
        ";",
        "send-keys",
        "-t",
        &target,
        "Enter",
    ]
    .iter()
    .map(|word| (*word).to_owned())
    .collect()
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
            send(self, arguments).await?;
        }
        Ok(())
    }

    async fn read_agent_screen(&self, pane: TerminalPaneId) -> anyhow::Result<AgentDialogScreen> {
        let screen = self.capture_pane(pane, None).await?;
        Ok(AgentDialogScreen::from_pane_text(&screen))
    }

    async fn send_resume_command(
        &self,
        session: &SessionName,
        command: &AgentResumeCommand,
    ) -> anyhow::Result<()> {
        send(self, resume_arguments(session, command)).await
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

    #[test]
    fn a_resume_command_is_typed_literally_into_the_sessions_active_pane() {
        use mimux_models::agents::{
            AgentActivity, AgentConversationId, AgentHarness, AgentHostName, AgentSubagents,
            AgentTaskIds, AgentThread, AgentThreadKey, AgentThreadVersion, AgentTime, ClaudeHome,
        };

        let at = AgentTime::from_unix_micros(1);
        let thread = AgentThread {
            key: AgentThreadKey {
                harness: AgentHarness::ClaudeCode,
                conversation: AgentConversationId::try_new("c-1".to_owned()).unwrap(),
            },
            owner: AgentHostName::try_new("tower".to_owned()).unwrap(),
            version: AgentThreadVersion::default(),
            session: None,
            pane: TerminalPaneId::new(1),
            working_directory: None,
            claude_home: ClaudeHome::try_new("/home/ana/.claude-work".to_owned()).ok(),
            title: None,
            tasks: AgentTaskIds::default(),
            activity: AgentActivity::Done(None),
            typed_answer: None,
            turn_started_at: None,
            activity_changed_at: at,
            reported_at: at,
            context: None,
            context_tokens: None,
            subagents: AgentSubagents::default(),
            first_seen_at: at,
            ended: None,
        };
        let session = SessionName::try_new("orchard-2".to_owned()).unwrap();
        assert_eq!(
            resume_arguments(&session, &AgentResumeCommand::from_thread(&thread)),
            [
                "send-keys",
                "-t",
                "=orchard-2:",
                "-l",
                "--",
                "CLAUDE_CONFIG_DIR=/home/ana/.claude-work claude --resume c-1",
                ";",
                "send-keys",
                "-t",
                "=orchard-2:",
                "Enter",
            ]
        );
    }
}
