//! Application layer: vertical feature slices (one cqrsy command/query plus
//! its handler per file) and the ports they call. Handlers orchestrate domain
//! logic through port traits; concrete adapters live in `infra`, wiring in the
//! `sapp-serve` process root.

pub mod files;
pub mod ports;
pub mod sessions;
pub mod tab_profiles;
pub mod terminal;
pub mod tracking;

#[cfg(test)]
pub mod testing;
