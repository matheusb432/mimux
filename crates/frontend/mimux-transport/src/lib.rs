//! Sans-I/O client connection state machine.

pub mod client;
pub mod limits;

/// Monotonic milliseconds from an arbitrary epoch supplied by the client driver.
pub type Millis = u64;
