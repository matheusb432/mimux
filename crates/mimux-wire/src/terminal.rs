use serde::{Deserialize, Serialize};

pub const HEARTBEAT_PERIOD_MS: u64 = 20_000;
pub const LIVENESS_TIMEOUT_MS: u64 = 45_000;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TerminalClientMessage {
    Resize { cols: u16, rows: u16 },
    HeartbeatAck,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TerminalServerMessage {
    Mode { attach: bool },
    Cwd { label: String },
    Heartbeat,
}

#[must_use]
pub fn decode_terminal_server_message(text: &str) -> Option<TerminalServerMessage> {
    serde_json::from_str(text).ok()
}

/// Encodes a server control message as JSON.
///
/// # Errors
///
/// Returns the serializer error if the wire representation cannot be encoded.
pub fn encode_terminal_server_message(
    message: &TerminalServerMessage,
) -> serde_json::Result<String> {
    serde_json::to_string(message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_resize_has_exact_json() {
        let message = TerminalClientMessage::Resize {
            cols: 120,
            rows: 40,
        };
        let json = serde_json::to_string(&message).expect("client message serializes");

        assert_eq!(json, r#"{"type":"resize","cols":120,"rows":40}"#);
        assert_eq!(
            serde_json::from_str::<TerminalClientMessage>(&json)
                .expect("client message deserializes"),
            message
        );
    }

    #[test]
    fn client_heartbeat_ack_has_exact_json() {
        let json = serde_json::to_string(&TerminalClientMessage::HeartbeatAck)
            .expect("client message serializes");

        assert_eq!(json, r#"{"type":"heartbeat_ack"}"#);
        assert_eq!(
            serde_json::from_str::<TerminalClientMessage>(&json)
                .expect("client message deserializes"),
            TerminalClientMessage::HeartbeatAck
        );
    }

    #[test]
    fn server_mode_has_exact_json() -> serde_json::Result<()> {
        let message = TerminalServerMessage::Mode { attach: true };
        let json = encode_terminal_server_message(&message)?;

        assert_eq!(json, r#"{"type":"mode","attach":true}"#);
        assert_eq!(decode_terminal_server_message(&json), Some(message));
        Ok(())
    }

    #[test]
    fn server_cwd_has_exact_json() -> serde_json::Result<()> {
        let message = TerminalServerMessage::Cwd {
            label: "~/projects".to_owned(),
        };
        let json = encode_terminal_server_message(&message)?;

        assert_eq!(json, r#"{"type":"cwd","label":"~/projects"}"#);
        assert_eq!(decode_terminal_server_message(&json), Some(message));
        Ok(())
    }

    #[test]
    fn server_heartbeat_has_exact_json() -> serde_json::Result<()> {
        let message = TerminalServerMessage::Heartbeat;
        let json = encode_terminal_server_message(&message)?;

        assert_eq!(json, r#"{"type":"heartbeat"}"#);
        assert_eq!(decode_terminal_server_message(&json), Some(message));
        Ok(())
    }

    #[test]
    fn invalid_client_frames_are_rejected() {
        assert!(serde_json::from_str::<TerminalClientMessage>(r#"{"type":"bogus"}"#).is_err());
        assert!(
            serde_json::from_str::<TerminalClientMessage>(
                r#"{"type":"resize","cols":"120","rows":40}"#
            )
            .is_err()
        );
    }

    #[test]
    fn invalid_server_frames_are_ignored() {
        assert_eq!(decode_terminal_server_message(r#"{"type":"bogus"}"#), None);
        assert_eq!(
            decode_terminal_server_message(r#"{"v":1,"seq":7,"ev":"output","text":"hi"}"#),
            None
        );
        assert_eq!(decode_terminal_server_message("not json"), None);
        assert_eq!(decode_terminal_server_message("{}"), None);
    }
}
