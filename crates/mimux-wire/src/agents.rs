//! Agent reports from Claude Code's and Codex's hooks, and their gRPC contract.

pub mod claude_hook;
pub mod codex_hook;
pub mod session_environment;

#[cfg(feature = "grpc")]
pub use crate::grpc::agents::{AgentAnswerRequest, AgentReportRequest};
