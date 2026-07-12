//! Terminal vertical: read-only operations, the terminal-open policy (what
//! tapping a tab means, and resolving it into a plan) in `open`/`resolve_open`,
//! plus the pure child-command policy used by the raw PTY attach path.

pub mod child;
pub mod open;
pub mod resolve_open;
