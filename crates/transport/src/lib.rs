//! Sans-I/O transport protocol for sapp-serve. Pure state machines fed bytes and
//! an injected millisecond clock; they emit effects the driver executes. No
//! sockets, tasks, or wall-clock reads live here.

pub mod client;
pub mod limits;
pub mod protocol;
pub mod server;

/// Monotonic milliseconds from an arbitrary epoch. The driver supplies it
/// (server: `Instant` delta; client: `performance.now()`); the cores never read
/// a clock themselves.
pub type Millis = u64;
