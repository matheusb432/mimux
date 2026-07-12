//! Infrastructure layer: concrete adapters implementing the `application`
//! ports — zellij/loom CLIs, locked atomic file stores, Claude
//! registry/transcript readers, pty plumbing, clock, and local filesystem.
//! Depends inward only; never on the process root.

pub mod agents_file;
pub mod loom;
pub mod atomic_store;
pub mod claude_registry;
pub mod clock;
pub mod fs;
pub mod hermetic;
pub mod hub;
pub mod pty;
pub mod registry;
pub mod tab_profiles_file;
pub mod tail;
pub mod transcript;
pub mod zellij;
