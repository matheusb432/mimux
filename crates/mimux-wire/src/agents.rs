//! Agent reports from Claude Code's and Codex's hooks, and their gRPC contract.

pub mod claude_hook;
pub mod codex_hook;
#[cfg(feature = "grpc")]
pub mod report_spool;
pub mod session_environment;
pub mod transcript_line;
#[cfg(feature = "grpc")]
pub mod watch_environment;

#[cfg(feature = "grpc")]
pub use crate::grpc::{
    agent_threads::{
        AgentResumeRequest, decode_page_token, decode_thread_key, sync_rows_responses,
    },
    agent_transcripts::{
        decode_transcript_filter, decode_transcript_page_token, decode_transcript_text_scope,
        encode_transcript_text_scope,
    },
    agents::{AgentAnswerRequest, AgentReportRequest, follow_agents},
};
