//! Sans-I/O client connection state machine.

pub mod client;
pub mod heartbeat;
pub mod held_input;
pub mod limits;
pub mod pause;
pub mod round_trip;

/// Monotonic milliseconds from an arbitrary epoch supplied by the client driver.
pub type Millis = u64;
