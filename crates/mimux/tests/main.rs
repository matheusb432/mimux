#![cfg(target_os = "linux")]

//! One integration test binary, so a dependency change links it once instead of once per file.

mod agent_transcripts;
mod agents;
mod installation;
mod mcp;
mod support;
mod workspace_watch;
