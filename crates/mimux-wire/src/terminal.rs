use mimux_models::SessionName;
use serde::{Deserialize, Serialize};

pub const HEARTBEAT_PERIOD_MS: u64 = 20_000;
pub const LIVENESS_TIMEOUT_MS: u64 = 45_000;

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub struct TerminalWebSocketQuery {
    pub session_name: Option<SessionName>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "type")]
pub enum TerminalClientMessage {
    Resize { cols: u16, rows: u16 },
    HeartbeatAck,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "code", content = "details", rename_all = "snake_case")]
pub enum TerminalRejection {
    SessionNotFound { session_name: SessionName },
    SessionInspectionFailed,
    OpenFailed,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(tag = "type")]
pub enum TerminalServerMessage {
    Heartbeat,
    Rejected { error: TerminalRejection },
    Ended,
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
    fn terminal_query_uses_typed_semantically_qualified_fields() {
        let query = serde_json::from_str::<TerminalWebSocketQuery>(r#"{"session_name":"work"}"#)
            .expect("terminal query");

        assert_eq!(
            query.session_name.as_ref().map(SessionName::as_ref),
            Some("work")
        );
        assert_eq!(
            serde_json::to_string(&query).unwrap(),
            r#"{"session_name":"work"}"#
        );
        assert!(
            serde_json::from_str::<TerminalWebSocketQuery>(r#"{"session_name":"   "}"#).is_err()
        );
    }

    #[test]
    fn client_resize_has_exact_json() {
        let message = TerminalClientMessage::Resize {
            cols: 120,
            rows: 40,
        };
        let json = serde_json::to_string(&message).expect("client message serializes");

        assert_eq!(json, r#"{"type":"Resize","cols":120,"rows":40}"#);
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

        assert_eq!(json, r#"{"type":"HeartbeatAck"}"#);
        assert_eq!(
            serde_json::from_str::<TerminalClientMessage>(&json)
                .expect("client message deserializes"),
            TerminalClientMessage::HeartbeatAck
        );
    }

    #[test]
    fn server_heartbeat_has_exact_json() -> serde_json::Result<()> {
        let message = TerminalServerMessage::Heartbeat;
        let json = encode_terminal_server_message(&message)?;

        assert_eq!(json, r#"{"type":"Heartbeat"}"#);
        assert_eq!(decode_terminal_server_message(&json), Some(message));
        Ok(())
    }

    #[test]
    fn server_rejection_has_exact_json() -> serde_json::Result<()> {
        let message = TerminalServerMessage::Rejected {
            error: TerminalRejection::SessionNotFound {
                session_name: SessionName::try_new("work".to_owned()).expect("valid session name"),
            },
        };
        let json = encode_terminal_server_message(&message)?;

        assert_eq!(
            json,
            r#"{"type":"Rejected","error":{"code":"session_not_found","details":{"session_name":"work"}}}"#
        );
        assert_eq!(decode_terminal_server_message(&json), Some(message));
        Ok(())
    }

    #[test]
    fn server_inspection_failure_has_exact_json() -> serde_json::Result<()> {
        let message = TerminalServerMessage::Rejected {
            error: TerminalRejection::SessionInspectionFailed,
        };
        let json = encode_terminal_server_message(&message)?;

        assert_eq!(
            json,
            r#"{"type":"Rejected","error":{"code":"session_inspection_failed"}}"#
        );
        assert_eq!(decode_terminal_server_message(&json), Some(message));
        Ok(())
    }

    #[test]
    fn server_open_failure_has_exact_json() -> serde_json::Result<()> {
        let message = TerminalServerMessage::Rejected {
            error: TerminalRejection::OpenFailed,
        };
        let json = encode_terminal_server_message(&message)?;

        assert_eq!(
            json,
            r#"{"type":"Rejected","error":{"code":"open_failed"}}"#
        );
        assert_eq!(decode_terminal_server_message(&json), Some(message));
        Ok(())
    }

    #[test]
    fn server_ended_has_exact_json() -> serde_json::Result<()> {
        let message = TerminalServerMessage::Ended;
        let json = encode_terminal_server_message(&message)?;

        assert_eq!(json, r#"{"type":"Ended"}"#);
        assert_eq!(decode_terminal_server_message(&json), Some(message));
        Ok(())
    }

    #[test]
    fn invalid_client_frames_are_rejected() {
        assert!(serde_json::from_str::<TerminalClientMessage>(r#"{"type":"bogus"}"#).is_err());
        assert!(
            serde_json::from_str::<TerminalClientMessage>(
                r#"{"type":"Resize","cols":"120","rows":40}"#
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
