//! A pane's screen, or the last lines of its history and screen, as plain text.

use std::fmt::Write as _;

use mimux_client::{MimuxClient, host_request};
use mimux_models::{
    SessionName,
    terminal::{TERMINAL_CAPTURE_LINES_MAX, TerminalCaptureLineCount},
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
    /// Last lines to read, up to 2000; defaults to the screen.
    lines: Option<u32>,
}

/// What one capture read.
pub(crate) struct Captured {
    pub(crate) pane: TerminalPaneId,
    /// Each line ends in a newline.
    pub(crate) text: String,
    /// Whether the server's byte bound dropped earlier lines.
    pub(crate) truncated: bool,
}

pub(crate) async fn execute(server: &Server, parameters: Parameters) -> Result<String, ToolError> {
    let target = PaneTarget::parse(
        &parameters.session,
        parameters.host.as_deref(),
        parameters.pane.as_deref(),
    )?;
    let lines = parameters
        .lines
        .map(|lines| {
            TerminalCaptureLineCount::try_new(lines).map_err(|_| {
                ToolError::InvalidInput(format!("lines is 1 to {TERMINAL_CAPTURE_LINES_MAX}"))
            })
        })
        .transpose()?;
    let connection = server.connect().await?;
    let captured = capture(&connection.client, &target, lines).await?;
    Ok(render(&target.session, &captured))
}

/// Reads `target`'s screen, or its last `lines` of history and screen.
pub(crate) async fn capture(
    client: &MimuxClient,
    target: &PaneTarget,
    lines: Option<TerminalCaptureLineCount>,
) -> Result<Captured, ToolError> {
    let response = client
        .terminal_sessions()
        .capture_terminal_session(host_request(pb::CaptureTerminalSessionRequest {
            session_name: target.session.to_string(),
            host: target.host.as_ref().map(ToString::to_string),
            pane_id: target.pane.map(TerminalPaneId::get),
            line_count: lines.map(|lines| lines.get().into()),
        }))
        .await
        .map_err(ToolError::rpc)?
        .into_inner();
    Ok(Captured {
        pane: TerminalPaneId::new(response.pane_id),
        text: response.text,
        truncated: response.truncated,
    })
}

fn render(session: &SessionName, captured: &Captured) -> String {
    let mut text = format!(
        "session: {session}\npane: {}\n",
        vocabulary::pane_text(captured.pane)
    );
    render_text(captured, &mut text);
    text
}

/// The captured text after a blank line, noting dropped lines before it.
pub(crate) fn render_text(captured: &Captured, text: &mut String) {
    if captured.truncated {
        text.push_str("truncated: earlier lines passed the server's bound\n");
    }
    if captured.text.is_empty() {
        text.push_str("text: none\n");
    } else {
        let _ = write!(text, "\n{}", captured.text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn captured(text: &str, truncated: bool) -> Captured {
        Captured {
            pane: TerminalPaneId::new(3),
            text: text.to_owned(),
            truncated,
        }
    }

    #[test]
    fn the_lines_doc_states_the_bound_the_server_applies() {
        assert!(
            crate::fixtures::field_doc::<Parameters>("lines").contains(&format!(
                "up to {};",
                mimux_models::terminal::TERMINAL_CAPTURE_LINES_MAX
            ))
        );
    }

    #[test]
    fn captures_follow_a_header_naming_the_pane_and_any_dropped_lines() {
        let session = SessionName::try_new("mux".to_owned()).unwrap();

        assert_eq!(
            render(&session, &captured("$ ls\nCargo.toml\n", false)),
            "session: mux\npane: %3\n\n$ ls\nCargo.toml\n"
        );
        assert_eq!(
            render(&session, &captured("tail\n", true)),
            "session: mux\npane: %3\ntruncated: earlier lines passed the server's bound\n\ntail\n"
        );
        assert_eq!(
            render(&session, &captured("", false)),
            "session: mux\npane: %3\ntext: none\n"
        );
    }
}
