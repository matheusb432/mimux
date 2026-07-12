//! Typed control frames shared by both drivers. Server→client control is
//! `TermServerMsg` (JSON text, tagged `type`); rich application payload stays
//! `wire::Envelope`; PTY output stays a binary frame. Replaces the hand-built
//! JSON string literals the drivers used to `format!`.

use serde::{Deserialize, Serialize};
use wire::Envelope;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TermServerMsg {
    Mode { attach: bool },
    Cwd { label: String },
    Heartbeat,
    Reset,
}

/// One decoded server→client Text frame: either a typed control frame
/// (`TermServerMsg`, tagged `type`) or a rich application `Envelope` (tagged
/// `v`/`seq`/`ev`). The two shapes are disjoint on the wire, so a frame is at
/// most one of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerText {
    Control(TermServerMsg),
    Envelope(Envelope),
}

/// Classify a server→client Text frame. Tries the control shape first (a strict
/// `type`-tagged enum), then the rich `Envelope`; returns `None` for a frame
/// that is neither, which the driver ignores rather than crashing on. Binary PTY
/// output is never a Text frame and is handled before this is reached.
#[must_use]
pub fn decode_server_text(text: &str) -> Option<ServerText> {
    if let Ok(msg) = serde_json::from_str::<TermServerMsg>(text) {
        return Some(ServerText::Control(msg));
    }
    if let Ok(env) = serde_json::from_str::<Envelope>(text) {
        return Some(ServerText::Envelope(env));
    }
    None
}

/// # Panics
///
/// Never in practice: `TermServerMsg` is a finite enum of plain fields, so
/// `serde_json` serialization cannot fail for it.
#[must_use]
pub fn encode_term_server(msg: &TermServerMsg) -> String {
    // Total over a finite enum of plain fields; a serialize failure is
    // impossible, so unwrap is correct here (unlike the old unwrap_or_default
    // that could emit an empty frame).
    serde_json::to_string(msg).expect("TermServerMsg always serializes")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_frame_matches_legacy_literal() {
        assert_eq!(
            encode_term_server(&TermServerMsg::Mode { attach: true }),
            r#"{"type":"mode","attach":true}"#
        );
    }

    #[test]
    fn heartbeat_frame_shape() {
        assert_eq!(
            encode_term_server(&TermServerMsg::Heartbeat),
            r#"{"type":"heartbeat"}"#
        );
    }

    #[test]
    fn reset_frame_shape() {
        assert_eq!(
            encode_term_server(&TermServerMsg::Reset),
            r#"{"type":"reset"}"#
        );
    }

    #[test]
    fn cwd_frame_round_trips() {
        let m = TermServerMsg::Cwd {
            label: "~/projects".into(),
        };
        let s = encode_term_server(&m);
        assert_eq!(s, r#"{"type":"cwd","label":"~/projects"}"#);
        assert_eq!(serde_json::from_str::<TermServerMsg>(&s).unwrap(), m);
    }

    #[test]
    fn decode_classifies_control_frames() {
        assert_eq!(
            decode_server_text(r#"{"type":"heartbeat"}"#),
            Some(ServerText::Control(TermServerMsg::Heartbeat))
        );
        assert_eq!(
            decode_server_text(r#"{"type":"reset"}"#),
            Some(ServerText::Control(TermServerMsg::Reset))
        );
        assert_eq!(
            decode_server_text(r#"{"type":"mode","attach":true}"#),
            Some(ServerText::Control(TermServerMsg::Mode { attach: true }))
        );
    }

    #[test]
    fn decode_classifies_envelope_frames() {
        let frame = r#"{"v":1,"seq":7,"ev":"output","text":"hi"}"#;
        match decode_server_text(frame) {
            Some(ServerText::Envelope(env)) => {
                assert_eq!(env.seq, 7);
                assert_eq!(env.event, wire::Event::Output { text: "hi".into() });
            }
            other => panic!("expected an envelope, got {other:?}"),
        }
    }

    #[test]
    fn decode_rejects_neither() {
        // A control frame's `type` tag with an unknown value is not a
        // TermServerMsg, and it has no `v`/`seq`/`ev`, so it is not an Envelope.
        assert_eq!(decode_server_text(r#"{"type":"bogus"}"#), None);
        assert_eq!(decode_server_text("not json"), None);
        assert_eq!(decode_server_text("{}"), None);
    }
}
