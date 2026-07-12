//! Domain layer: entities, value objects, invariants, and state transitions.
//! Pure by construction — no I/O crates in the dependency tree; adapters live
//! in `infra`, wiring in the `sapp-serve` process root.

pub mod repos;
pub mod sessions;
pub mod terminal;
pub mod tracking;
