//! The per-session tracked-agent record and its lifecycle status.

/// Lifecycle status of a hook-tracked Claude Code session. Serialized
/// `snake_case` into the persisted store; the wire layer carries its own
/// `AgentStatus` mirror, mapped in the application layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentStatus {
    Running,
    Ended,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AgentRecord {
    pub agent: String,
    pub cwd: String,
    pub started_at: String,
    pub last_seen: String,
    pub turn_count: u32,
    pub status: AgentStatus,
    pub ended_at: Option<String>,
    /// The Claude session id last reported by a hook event (`session_id` in
    /// every payload). `None` on records written before identity capture.
    #[serde(default)]
    pub session_id: Option<String>,
    /// The Claude session title, captured from the live-session registry while
    /// the session runs (the registry is live-only).
    #[serde(default)]
    pub title: Option<String>,
    /// Absolute path to Claude's native transcript, from the `transcript_path`
    /// field every hook payload carries — the sole source the server streams
    /// the conversation from. `None` on records written before capture.
    #[serde(default)]
    pub transcript_path: Option<String>,
}
