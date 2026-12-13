//! Lists, reads, and types into this machine's herdr-core terminals, one pane per session, and
//! types agents' answers and resume commands into them.

use std::time::Duration;

use anyhow::Context as _;
use mimux_application::ports::{AgentInputClient, TerminalPaneClient};
use mimux_models::{
    SessionName, TerminalNamedKey,
    agents::{AgentDialogScreen, AgentInput, AgentKeystroke, AgentResumeCommand},
    terminal::{
        TerminalCaptureLineCount, TerminalInputKey, TerminalPaneInput, TerminalSessionPanes,
    },
    terminal_activity::TerminalPaneId,
};
use serde::de::DeserializeOwned;
use serde_json::json;

use super::{
    HerdrCore, decode_output,
    reply::{HerdrCoreReply, TerminalListing, TerminalText},
};
use crate::{
    multiplexer::{KEYSTROKE_INTERVAL, driver::MultiplexerDriver as _},
    tmux::activity::run_bounded,
};

const CAPTURE_DURATION_MAX: Duration = Duration::from_secs(5);
/// Bounds what a read prints, above what callers keep of it once they trim line ends and
/// earlier lines.
const CAPTURE_OUTPUT_BYTES_MAX: u64 = 16 * 1024 * 1024;
/// `hc keys` waits until a person has not typed into the terminal for about three seconds.
const KEYS_DURATION_MAX: Duration = Duration::from_secs(10);
const KEYS_OUTPUT_BYTES_MAX: u64 = 64 * 1024;

/// One part of an input, typed after the part before it.
#[derive(Debug, Eq, PartialEq)]
enum InputPart<'a> {
    /// Typed literally, without Enter.
    Text(&'a str),
    /// A key by herdr-core's name, such as `enter` or `ctrl+c`.
    Key(String),
}

/// herdr-core's name for `key`, which `hc keys` encodes for the program's keyboard modes.
fn key_name(key: TerminalInputKey) -> String {
    match key {
        TerminalInputKey::Named(key) => named_key_name(key).to_owned(),
        TerminalInputKey::BackTab => "shift+tab".to_owned(),
        TerminalInputKey::Control(letter) => format!("ctrl+{}", letter.get()),
    }
}

const fn named_key_name(key: TerminalNamedKey) -> &'static str {
    match key {
        TerminalNamedKey::Enter => "enter",
        TerminalNamedKey::Escape => "esc",
        TerminalNamedKey::Tab => "tab",
        TerminalNamedKey::Backspace => "backspace",
        TerminalNamedKey::ArrowUp => "up",
        TerminalNamedKey::ArrowDown => "down",
        TerminalNamedKey::ArrowLeft => "left",
        TerminalNamedKey::ArrowRight => "right",
        TerminalNamedKey::Home => "home",
        TerminalNamedKey::End => "end",
        TerminalNamedKey::PageUp => "pageup",
        TerminalNamedKey::PageDown => "pagedown",
        TerminalNamedKey::Insert => "insert",
        TerminalNamedKey::Delete => "delete",
        TerminalNamedKey::F1 => "f1",
        TerminalNamedKey::F2 => "f2",
        TerminalNamedKey::F3 => "f3",
        TerminalNamedKey::F4 => "f4",
        TerminalNamedKey::F5 => "f5",
        TerminalNamedKey::F6 => "f6",
        TerminalNamedKey::F7 => "f7",
        TerminalNamedKey::F8 => "f8",
        TerminalNamedKey::F9 => "f9",
        TerminalNamedKey::F10 => "f10",
        TerminalNamedKey::F11 => "f11",
        TerminalNamedKey::F12 => "f12",
    }
}

fn enter() -> InputPart<'static> {
    InputPart::Key(named_key_name(TerminalNamedKey::Enter).to_owned())
}

/// The parts that type `input`: its text, then each key, then Enter when it submits, each on
/// its own so a program that reads input arriving together as one paste still reads the keys
/// as keys.
fn pane_input_parts(input: &TerminalPaneInput) -> Vec<InputPart<'_>> {
    input
        .text()
        .map(|text| InputPart::Text(text.as_ref()))
        .into_iter()
        .chain(
            input
                .keys()
                .iter()
                .map(|key| InputPart::Key(key_name(*key))),
        )
        .chain(input.submit().then(enter))
        .collect()
}

fn agent_input_parts(input: &AgentInput) -> Vec<InputPart<'_>> {
    match input {
        AgentInput::Digit(digit) => vec![InputPart::Key(digit.to_string())],
        AgentInput::Escape => vec![InputPart::Key(
            named_key_name(TerminalNamedKey::Escape).to_owned(),
        )],
        AgentInput::Line(text) => vec![InputPart::Text(text), enter()],
        AgentInput::Keystrokes(keystrokes) => keystrokes
            .iter()
            .map(|keystroke| match keystroke {
                AgentKeystroke::Digit(digit) => InputPart::Key(digit.to_string()),
                AgentKeystroke::Down => {
                    InputPart::Key(named_key_name(TerminalNamedKey::ArrowDown).to_owned())
                }
                AgentKeystroke::Enter => enter(),
                AgentKeystroke::Text(text) => InputPart::Text(text.as_ref()),
            })
            .collect(),
    }
}

/// The address of the terminal `pane` numbers, which `hc` commands target.
fn terminal_address(pane: TerminalPaneId) -> anyhow::Result<String> {
    pane.herdr_core_address()
        .context("herdr-core numbers its terminals from 1")
}

impl HerdrCore {
    /// Runs `hc <arguments> --json` within `duration_max` and decodes its answer.
    async fn ask<T: DeserializeOwned>(
        &self,
        action: &str,
        arguments: &[&str],
        duration_max: Duration,
        output_bytes_max: u64,
    ) -> anyhow::Result<T> {
        let mut command = tokio::process::Command::from(self.command(None));
        command.args(arguments).arg("--json");
        let output = run_bounded(command, duration_max, output_bytes_max, |_, _| false)
            .await
            .with_context(|| format!("running hc to {action}"))?;
        let output = std::process::Output {
            status: output.status,
            stdout: output.stdout,
            stderr: output.stderr,
        };
        match decode_output(action, &output).map_err(anyhow::Error::msg)? {
            HerdrCoreReply::Answered(answer) => Ok(answer),
            HerdrCoreReply::Failed(failure) => {
                anyhow::bail!("herdr-core failed to {action}: {}", failure.message())
            }
        }
    }

    /// Types each of `parts` into `terminal`, a name or an address, [`KEYSTROKE_INTERVAL`]
    /// after the one before.
    async fn type_parts(&self, terminal: &str, parts: Vec<InputPart<'_>>) -> anyhow::Result<()> {
        for (index, part) in parts.into_iter().enumerate() {
            if index > 0 {
                tokio::time::sleep(KEYSTROKE_INTERVAL).await;
            }
            match part {
                InputPart::Text(text) => self.type_text(terminal, text).await?,
                InputPart::Key(key) => {
                    self.ask::<serde_json::Value>(
                        "press keys",
                        &["keys", terminal, &key],
                        KEYS_DURATION_MAX,
                        KEYS_OUTPUT_BYTES_MAX,
                    )
                    .await?;
                }
            }
        }
        Ok(())
    }
}

impl TerminalPaneClient for HerdrCore {
    async fn list_panes(&self) -> anyhow::Result<Vec<TerminalSessionPanes>> {
        // `hc ls` leaves out each terminal's processes, which the API's records name.
        let listing = self.call_api("terminal.list", &json!({})).await?;
        let listing: TerminalListing = serde_json::from_value(listing)
            .context("herdr-core listed terminals in another shape")?;
        Ok(listing.local_panes())
    }

    async fn capture_pane(
        &self,
        pane: TerminalPaneId,
        history_lines: Option<TerminalCaptureLineCount>,
    ) -> anyhow::Result<String> {
        let address = terminal_address(pane)?;
        let lines = history_lines
            .map_or(0, TerminalCaptureLineCount::get)
            .to_string();
        let read: TerminalText = self
            .ask(
                "read a terminal",
                &["read", &address, "--lines", &lines],
                CAPTURE_DURATION_MAX,
                CAPTURE_OUTPUT_BYTES_MAX,
            )
            .await?;
        Ok(read.text)
    }

    async fn send_input(
        &self,
        pane: TerminalPaneId,
        input: &TerminalPaneInput,
    ) -> anyhow::Result<()> {
        self.type_parts(&terminal_address(pane)?, pane_input_parts(input))
            .await
    }
}

/// Types into this machine's herdr-core terminals.
impl AgentInputClient for HerdrCore {
    async fn send_agent_input(
        &self,
        pane: TerminalPaneId,
        input: AgentInput,
    ) -> anyhow::Result<()> {
        self.type_parts(&terminal_address(pane)?, agent_input_parts(&input))
            .await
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
        // A session's terminal carries the session's name.
        self.type_parts(
            session.as_ref(),
            vec![InputPart::Text(command.as_str()), enter()],
        )
        .await
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        agents::AgentFreeAnswer,
        terminal::{TerminalControlLetter, TerminalInputText},
    };

    use super::*;

    fn key(name: &str) -> InputPart<'static> {
        InputPart::Key(name.to_owned())
    }

    #[test]
    fn tmux_key_names_become_herdr_core_key_names() {
        let names = [
            "Enter", "Escape", "BSpace", "PPage", "NPage", "IC", "DC", "F12", "BTab", "C-c",
        ]
        .map(|name| key_name(name.parse().unwrap()));
        assert_eq!(
            names,
            [
                "enter",
                "esc",
                "backspace",
                "pageup",
                "pagedown",
                "insert",
                "delete",
                "f12",
                "shift+tab",
                "ctrl+c"
            ]
        );
        assert_eq!(
            key_name(TerminalInputKey::Control(
                TerminalControlLetter::try_new('D').unwrap()
            )),
            "ctrl+d"
        );
    }

    #[test]
    fn pane_input_types_its_text_then_each_key_then_enter() {
        let input = TerminalPaneInput::try_new(
            Some(TerminalInputText::try_new("ls -la".to_owned()).unwrap()),
            vec!["Tab".parse().unwrap(), "C-u".parse().unwrap()],
            true,
        )
        .unwrap();

        assert_eq!(
            pane_input_parts(&input),
            [
                InputPart::Text("ls -la"),
                key("tab"),
                key("ctrl+u"),
                key("enter")
            ]
        );
    }

    #[test]
    fn answers_type_digits_and_dialog_keys_by_name_and_text_literally() {
        assert_eq!(agent_input_parts(&AgentInput::Digit(2)), [key("2")]);
        assert_eq!(agent_input_parts(&AgentInput::Escape), [key("esc")]);
        assert_eq!(
            agent_input_parts(&AgentInput::Line("continue")),
            [InputPart::Text("continue"), key("enter")]
        );
        let answer = AgentFreeAnswer::try_new("use the stub".to_owned()).unwrap();
        assert_eq!(
            agent_input_parts(&AgentInput::Keystrokes(vec![
                AgentKeystroke::Down,
                AgentKeystroke::Digit(3),
                AgentKeystroke::Text(answer),
                AgentKeystroke::Enter,
            ])),
            [
                key("down"),
                key("3"),
                InputPart::Text("use the stub"),
                key("enter")
            ]
        );
    }

    #[test]
    fn terminals_are_addressed_by_their_number() {
        assert_eq!(terminal_address(TerminalPaneId::new(20)).unwrap(), "t1b");
        assert!(terminal_address(TerminalPaneId::new(0)).is_err());
    }
}
