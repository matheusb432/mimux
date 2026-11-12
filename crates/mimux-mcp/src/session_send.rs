//! Types text and named keys into a pane, whatever program runs there.

use mimux_client::host_request;
use mimux_models::{
    terminal::{TerminalInputKey, TerminalInputText, TerminalPaneInput},
    terminal_activity::TerminalPaneId,
};
use mimux_wire::pb;
use schemars::JsonSchema;
use serde::Deserialize;

use crate::{ToolError, connection::Server, pane_target::PaneTarget, vocabulary};

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct Parameters {
    session: String,
    host: Option<String>,
    /// Such as %3; defaults to the shown pane.
    pane: Option<String>,
    /// Typed literally.
    text: Option<String>,
    /// tmux keys typed after the text, such as Enter or C-c.
    keys: Option<Vec<String>>,
}

pub(crate) async fn execute(server: &Server, parameters: Parameters) -> Result<String, ToolError> {
    let target = PaneTarget::parse(
        &parameters.session,
        parameters.host.as_deref(),
        parameters.pane.as_deref(),
    )?;
    let input = decode_input(parameters.text, &parameters.keys.unwrap_or_default())?;
    let connection = server.connect().await?;
    let pane = connection
        .client
        .terminal_sessions()
        .send_terminal_input(host_request(pb::SendTerminalInputRequest {
            session_name: target.session.to_string(),
            host: target.host.as_ref().map(ToString::to_string),
            pane_id: target.pane.map(TerminalPaneId::get),
            text: input.text().map(|text| text.as_ref().to_owned()),
            keys: input.keys().iter().map(ToString::to_string).collect(),
            submit: input.submit(),
        }))
        .await
        .map_err(ToolError::rpc)?
        .into_inner()
        .pane_id;
    Ok(format!(
        "typed into {} {}; session_read shows the result\n",
        target.session,
        vocabulary::pane_text(TerminalPaneId::new(pane))
    ))
}

fn decode_input(text: Option<String>, keys: &[String]) -> Result<TerminalPaneInput, ToolError> {
    let invalid = |error: &dyn std::fmt::Display| ToolError::InvalidInput(error.to_string());
    let text = text
        .map(TerminalInputText::try_new)
        .transpose()
        .map_err(|error| invalid(&error))?;
    let keys = keys
        .iter()
        .map(|key| key.parse::<TerminalInputKey>())
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| invalid(&error))?;
    TerminalPaneInput::try_new(text, keys, false).map_err(|error| invalid(&error))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_takes_literal_text_and_tmux_key_names() {
        let input = decode_input(
            Some("git status".to_owned()),
            &["c-c".to_owned(), "Enter".to_owned()],
        )
        .unwrap();
        assert_eq!(input.text().map(AsRef::as_ref), Some("git status"));
        assert_eq!(
            input
                .keys()
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>(),
            ["C-c", "Enter"]
        );
        for (text, keys) in [
            (None, Vec::new()),
            (Some("\u{1b}[A"), Vec::new()),
            (None, vec!["Hyper".to_owned()]),
        ] {
            assert!(
                matches!(
                    decode_input(text.map(str::to_owned), &keys),
                    Err(ToolError::InvalidInput(_))
                ),
                "{text:?}"
            );
        }
    }
}
