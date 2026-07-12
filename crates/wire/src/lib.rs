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
    HeartbeatAck,
}

/// Lifecycle status of a hook-tracked Claude Code session — independent of
/// `Mode`, which is about per-turn transcript richness, not liveness.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentStatus {
    Running,
    Ended,
}

/// The `/sessions` listing entry. `Deserialize` so the client can decode the
/// HTTP response (server only serializes). `cwd`/`turn_count`/`last_seen`/
/// `status`/`session_id`/`title` come from the hook-fed tracked-agents store
/// and are `None` for a session with no tracked record (e.g. a plain shell
/// session). `name` is the zellij session name — the grouping key; `title` is
/// the Claude session's own title, the preferred display name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionInfo {
    pub name: String,
    pub mode: Mode,
    pub agent: Option<String>,
    pub cwd: Option<String>,
    pub turn_count: Option<u32>,
    pub last_seen: Option<String>,
    pub status: Option<AgentStatus>,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
}

/// One named group of "fixed" terminal tabs — a zellij session name per
/// entry, in no particular order. Persisted server-side as part of
/// `TabProfilesConfig`, not client localStorage, so every device sees the
/// same profiles.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabProfile {
    pub name: String,
    pub tabs: Vec<String>,
}

/// The whole tab-profiles store: every defined profile plus which one (if
/// any) is currently active. `active_profile`, when `Some`, always names an
/// entry in `profiles` — enforced by the server's application-layer
/// validation, not by this type itself.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct TabProfilesConfig {
    pub active_profile: Option<String>,
    pub profiles: Vec<TabProfile>,
}

/// `POST /tab-profiles/active` request body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetActiveProfile {
    pub profile: String,
}

/// `POST /tab-profiles/active/tabs` request body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddActiveTab {
    pub tab: String,
}

/// Kind of a directory entry in the Files tab. Symlinks are classified by their
/// target so the client knows whether tapping navigates or views.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FsEntryKind {
    Dir,
    File,
    SymlinkDir,
    SymlinkFile,
    Other,
}

impl FsEntryKind {
    /// True when tapping this entry should navigate into it rather than view it.
    pub fn is_dir_like(self) -> bool {
        matches!(self, FsEntryKind::Dir | FsEntryKind::SymlinkDir)
    }
}

/// One row of a `/fs/list` directory listing. `size` is present for file-like
/// entries only; `modified` is unix seconds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FsEntry {
    pub name: String,
    pub kind: FsEntryKind,
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(default)]
    pub modified: Option<u64>,
}

/// The `/fs/list` response: the canonical listed path, its parent (absent at
/// the filesystem root), and entries sorted dirs-first then by name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FsListing {
    pub path: String,
    pub parent: Option<String>,
    pub entries: Vec<FsEntry>,
}

/// Structured error body for `/fs/*` 4xx responses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FsError {
    pub error: String,
    pub path: String,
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
    fn client_msg_heartbeat_ack_round_trips() {
        let s = serde_json::to_string(&ClientMsg::HeartbeatAck).unwrap();
        assert_eq!(s, r#"{"type":"heartbeat_ack"}"#);
        assert_eq!(
            serde_json::from_str::<ClientMsg>(&s).unwrap(),
            ClientMsg::HeartbeatAck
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
            cwd: Some("/home/u/projects".into()),
            turn_count: Some(3),
            last_seen: Some("2026-07-01T09:10:00Z".into()),
            status: Some(AgentStatus::Running),
            session_id: Some("abc-123".into()),
            title: Some("fix-the-tests".into()),
        };
        let v = serde_json::to_string(&s).unwrap();
        assert_eq!(
            v,
            r#"{"name":"self","mode":"rich","agent":"claude","cwd":"/home/u/projects","turn_count":3,"last_seen":"2026-07-01T09:10:00Z","status":"running","session_id":"abc-123","title":"fix-the-tests"}"#
        );
        let back: SessionInfo = serde_json::from_str(&v).unwrap();
        assert_eq!(back, s);
    }

    #[test]
    fn session_info_with_no_tracked_data_serializes_nulls_and_round_trips() {
        let s = SessionInfo {
            name: "code".into(),
            mode: Mode::Terminal,
            agent: None,
            cwd: None,
            turn_count: None,
            last_seen: None,
            status: None,
            session_id: None,
            title: None,
        };
        let json = serde_json::to_string(&s).unwrap();
        assert_eq!(
            json,
            r#"{"name":"code","mode":"terminal","agent":null,"cwd":null,"turn_count":null,"last_seen":null,"status":null,"session_id":null,"title":null}"#
        );
        let back: SessionInfo = serde_json::from_str(&json).unwrap();
        assert_eq!(back, s);
    }

    #[test]
    fn agent_status_serializes_snake_case() {
        assert_eq!(
            serde_json::to_value(&AgentStatus::Running).unwrap(),
            "running"
        );
        assert_eq!(serde_json::to_value(&AgentStatus::Ended).unwrap(), "ended");
    }

    #[test]
    fn fs_listing_round_trips_and_kind_is_snake_case() {
        let l = FsListing {
            path: "/home/u".into(),
            parent: Some("/home".into()),
            entries: vec![
                FsEntry {
                    name: "self".into(),
                    kind: FsEntryKind::Dir,
                    size: None,
                    modified: Some(1_750_000_000),
                },
                FsEntry {
                    name: "notes.md".into(),
                    kind: FsEntryKind::File,
                    size: Some(1234),
                    modified: Some(1_750_000_001),
                },
            ],
        };
        let v = serde_json::to_value(&l).unwrap();
        assert_eq!(v["entries"][0]["kind"], "dir");
        assert_eq!(v["entries"][1]["kind"], "file");
        assert_eq!(v["entries"][1]["size"], 1234);
        let back: FsListing = serde_json::from_value(v).unwrap();
        assert_eq!(back, l);
    }

    #[test]
    fn fs_entry_kind_dir_likeness_drives_navigation() {
        assert!(FsEntryKind::Dir.is_dir_like());
        assert!(FsEntryKind::SymlinkDir.is_dir_like());
        assert!(!FsEntryKind::File.is_dir_like());
        assert!(!FsEntryKind::SymlinkFile.is_dir_like());
        assert!(!FsEntryKind::Other.is_dir_like());
        assert_eq!(
            serde_json::to_value(FsEntryKind::SymlinkDir).unwrap(),
            "symlink_dir"
        );
    }

    #[test]
    fn fs_error_round_trips() {
        let e = FsError {
            error: "not a directory".into(),
            path: "/etc/hosts".into(),
        };
        let json = serde_json::to_string(&e).unwrap();
        assert_eq!(json, r#"{"error":"not a directory","path":"/etc/hosts"}"#);
        let back: FsError = serde_json::from_str(&json).unwrap();
        assert_eq!(back, e);
    }

    #[test]
    fn tab_profiles_config_round_trips_through_json() {
        let cfg = TabProfilesConfig {
            active_profile: Some("work".into()),
            profiles: vec![TabProfile {
                name: "work".into(),
                tabs: vec!["proj-a".into(), "proj-b".into()],
            }],
        };
        let json = serde_json::to_string(&cfg).unwrap();
        let back: TabProfilesConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(back, cfg);
    }

    #[test]
    fn tab_profiles_config_default_is_empty_with_no_active_profile() {
        let cfg = TabProfilesConfig::default();
        assert_eq!(cfg.active_profile, None);
        assert!(cfg.profiles.is_empty());
    }

    #[test]
    fn set_active_profile_and_add_active_tab_round_trip_through_json() {
        let set = SetActiveProfile {
            profile: "work".into(),
        };
        let back: SetActiveProfile =
            serde_json::from_str(&serde_json::to_string(&set).unwrap()).unwrap();
        assert_eq!(back, set);

        let add = AddActiveTab {
            tab: "proj-a".into(),
        };
        let back: AddActiveTab =
            serde_json::from_str(&serde_json::to_string(&add).unwrap()).unwrap();
        assert_eq!(back, add);
    }
}
