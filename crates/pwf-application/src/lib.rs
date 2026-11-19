pub mod note;
pub mod ports;
pub mod project;
pub mod settings;
pub mod task;

/// Task fixtures for this crate's tests and, through the `testing` feature, the tasks module's
/// integration tests.
#[cfg(any(test, feature = "testing"))]
#[allow(
    clippy::unwrap_used,
    clippy::missing_panics_doc,
    clippy::must_use_candidate
)]
pub mod testing;
