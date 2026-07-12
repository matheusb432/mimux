//! Tracking vertical: the hook-fed session-tracking commands, one per Claude
//! Code hook event, plus their shared identity refresh. Handlers orchestrate
//! the pure `domain::tracking` transitions through the `AgentsRepo`,
//! `TitleRegistry`, and `Clock` ports; the thin `sapp-serve hook` shell parses
//! each payload into one of these commands and dispatches it through the
//! process root's `HookMediator`.

pub mod identity;
pub mod record_end;
pub mod record_start;
pub mod record_stop;

/// The tracking commands' shared failure mode: any persistence error surfaced
/// by the [`AgentsRepo`](crate::ports::AgentsRepo). The hook shell swallows it
/// (stderr only, always exit 0) so a broken store never blocks an agent's turn.
#[derive(Debug, thiserror::Error)]
pub enum TrackingError {
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}
