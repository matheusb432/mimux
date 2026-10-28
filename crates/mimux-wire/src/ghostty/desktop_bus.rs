//! The session-bus endpoint a desktop serves for the settings picker: `Execute` takes a JSON
//! [`Action`](super::Action) and answers the JSON [`State`](super::State), and the
//! `StateChanged` signal tells the picker to ask again.

use std::time::Duration;

pub const INTERFACE: &str = "io.github.mimux.Desktop1";
pub const PATH: &str = "/io/github/mimux/Desktop";
/// Longer requests are refused before decoding.
pub const REQUEST_BYTES_MAX: usize = 16_384;
/// How long a desktop lets a request wait for its answer before failing it.
pub const REPLY_TIMEOUT: Duration = Duration::from_secs(30);

/// The well-known name of the desktop serving `port`.
#[must_use]
pub fn name(port: u16) -> String {
    format!("io.github.mimux.Desktop.p{port}")
}
