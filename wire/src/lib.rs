//! Wire-protocol vocabulary for the structured stream (server<->client).
//! Pure serde only — no I/O. Shared by `sapp-serve` (re-exported as
//! `sapp_serve::event`) and the Leptos client (`wire::*`). `seq` is assigned by
//! the server's streaming layer; the `Envelope` is composed at send time.

use serde::{Deserialize, Serialize};

/// Which renderer the client should mount for this session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Rich,
    Terminal,
}

/// Lifecycle state of a `step`, updated in place on the client by `id`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepState {
    Running,
    Done,
    Warn,
}

/// A single line of a diff hunk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hunk {
    pub op: HunkOp,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HunkOp {
    Add,
    Del,
    Ctx,
}

/// One selectable option in a structured prompt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InputOption {
    pub label: String,
    pub description: String,
}

/// A server->client semantic event. Serializes with an internal `ev` tag.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "ev", rename_all = "snake_case")]
pub enum Event {
    Session {
        name: String,
        cwd: String,
        agent: Option<String>,
        mode: Mode,
    },
    Prompt {
        id: String,
        text: String,
    },
    Step {
        id: String,
        text: String,
        state: StepState,
        #[serde(skip_serializing_if = "Option::is_none", default)]
        detail: Option<String>,
    },
    Diff {
        id: String,
        file: String,
        hunks: Vec<Hunk>,
    },
    Status {
        text: String,
        busy: bool,
    },
    Warning {
        text: String,
    },
    Output {
        text: String,
    },
    InputRequest {
        id: String,
        header: String,
        question: String,
        options: Vec<InputOption>,
        multi: bool,
    },
    TurnEnd {
        id: String,
    },
    Error {
        text: String,
    },
}

/// The framed envelope on the wire: `{ "v":1, "seq":N, "ev":..., ... }`.
/// `Deserialize` so the client can decode it (server only serializes).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Envelope {
    pub v: u8,
    pub seq: u64,
    #[serde(flatten)]
    pub event: Event,
}

/// A client->server message (JSON `Text` frames). `Serialize` so the client can
/// encode it (server only deserializes). Raw keystroke `Binary` frames are
/// handled in the transport layer, not here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientMsg {
    Send {
        text: String,
    },
    Intent {
        id: String,
    },
    Answer {
        id: String,
        #[serde(default)]
        selected: Vec<String>,
        #[serde(default)]
        text: Option<String>,
    },
    Resize {
        cols: u16,
        rows: u16,
    },
    Resume {
        after: u64,
    },
}

/// The `/sessions` listing entry. `Deserialize` so the client can decode the
/// HTTP response (server only serializes).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionInfo {
    pub name: String,
    pub mode: Mode,
    pub agent: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn step_envelope_serializes_with_v_seq_ev_and_snake_state() {
        let env = Envelope {
            v: 1,
            seq: 7,
            event: Event::Step {
                id: "toolu_1".into(),
                text: "Edit calc.js".into(),
                state: StepState::Done,
                detail: None,
            },
        };
        let got: serde_json::Value = serde_json::to_value(&env).unwrap();
        assert_eq!(
            got,
            serde_json::json!({
                "v": 1, "seq": 7, "ev": "step",
                "id": "toolu_1", "text": "Edit calc.js", "state": "done"
            })
        );
    }

    #[test]
    fn diff_and_turn_end_use_snake_case_tags() {
        let diff = serde_json::to_value(&Event::Diff {
            id: "d1".into(),
            file: "calc.js".into(),
            hunks: vec![
                Hunk {
                    op: HunkOp::Del,
                    text: "a - b".into(),
                },
                Hunk {
                    op: HunkOp::Add,
                    text: "a + b".into(),
                },
            ],
        })
        .unwrap();
        assert_eq!(diff["ev"], "diff");
        assert_eq!(diff["hunks"][0]["op"], "del");
        assert_eq!(diff["hunks"][1]["op"], "add");

        let te = serde_json::to_value(&Event::TurnEnd { id: "u8".into() }).unwrap();
        assert_eq!(te["ev"], "turn_end");
    }

    #[test]
    fn session_event_serializes_mode_and_optional_agent() {
        let s = serde_json::to_value(&Event::Session {
            name: "self".into(),
            cwd: "~/projects".into(),
            agent: Some("claude".into()),
            mode: Mode::Rich,
        })
        .unwrap();
        assert_eq!(s["ev"], "session");
        assert_eq!(s["mode"], "rich");
        assert_eq!(s["agent"], "claude");
    }

    #[test]
    fn client_send_and_resume_deserialize() {
        let send: ClientMsg = serde_json::from_str(r#"{"type":"send","text":"hi"}"#).unwrap();
        assert_eq!(send, ClientMsg::Send { text: "hi".into() });

        let resume: ClientMsg = serde_json::from_str(r#"{"type":"resume","after":42}"#).unwrap();
        assert_eq!(resume, ClientMsg::Resume { after: 42 });
    }

    #[test]
    fn client_msg_serializes_with_snake_case_type_tag() {
        let v = serde_json::to_value(&ClientMsg::Send { text: "hi".into() }).unwrap();
        assert_eq!(v, serde_json::json!({"type": "send", "text": "hi"}));

        let intent = serde_json::to_value(&ClientMsg::Intent {
            id: "interrupt".into(),
        })
        .unwrap();
        assert_eq!(
            intent,
            serde_json::json!({"type": "intent", "id": "interrupt"})
        );
    }

    #[test]
    fn client_answer_defaults_empty_selection() {
        let a: ClientMsg = serde_json::from_str(r#"{"type":"answer","id":"q1"}"#).unwrap();
        assert_eq!(
            a,
            ClientMsg::Answer {
                id: "q1".into(),
                selected: vec![],
                text: None
            }
        );
    }

    #[test]
    fn client_unknown_type_is_rejected() {
        assert!(serde_json::from_str::<ClientMsg>(r#"{"type":"bogus"}"#).is_err());
    }

    // NEW: the client decodes the framed envelope — prove flatten + internally
    // tagged enum round-trips through deserialization (the client's hot path).
    #[test]
    fn envelope_round_trips_through_json() {
        let env = Envelope {
            v: 1,
            seq: 5,
            event: Event::Output {
                text: "hello".into(),
            },
        };
        let json = serde_json::to_string(&env).unwrap();
        assert_eq!(json, r#"{"v":1,"seq":5,"ev":"output","text":"hello"}"#);
        let back: Envelope = serde_json::from_str(&json).unwrap();
        assert_eq!(back, env);
    }

    #[test]
    fn session_info_round_trips() {
        let s = SessionInfo {
            name: "self".into(),
            mode: Mode::Rich,
            agent: Some("claude".into()),
        };
        let v = serde_json::to_string(&s).unwrap();
        assert_eq!(v, r#"{"name":"self","mode":"rich","agent":"claude"}"#);
        let back: SessionInfo = serde_json::from_str(&v).unwrap();
        assert_eq!(back, s);
    }

    #[test]
    fn session_info_with_no_agent_serializes_null_and_round_trips() {
        let s = SessionInfo {
            name: "code".into(),
            mode: Mode::Terminal,
            agent: None,
        };
        let json = serde_json::to_string(&s).unwrap();
        assert_eq!(json, r#"{"name":"code","mode":"terminal","agent":null}"#);
        let back: SessionInfo = serde_json::from_str(&json).unwrap();
        assert_eq!(back, s);
    }
}
