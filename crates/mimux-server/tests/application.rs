#![cfg(test)]

// Cargo requires integration tests to belong to a package; their source stays workspace-owned.
#[path = "../../../tests/application/mod.rs"]
mod application;
