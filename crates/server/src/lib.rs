//! Pure, side-effect-free logic for sapp-serve, unit-tested in isolation.
//! main.rs owns the actual sockets, pty, and process spawning.

// Wire-protocol types live in the shared `wire` crate (also used by the client).
// Re-exported as `event` so all existing `crate::event::*` / `sapp_serve::event::*`
// paths keep resolving unchanged.
pub use ::wire as event;
pub mod cli;
pub mod hook;
pub mod http;
pub mod ops;
pub mod paths;
pub mod picker;
pub mod state;
pub mod stream;

use std::net::IpAddr;

pub use application::terminal::child::{ChildSpec, ECHO_TERM, build_child};

/// Phase 0 binds loopback ONLY (no tunnel). main.rs refuses to start otherwise.
pub fn is_loopback(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback(),
        IpAddr::V6(v6) => v6.is_loopback(),
    }
}

/// Human-readable mode for the startup line.
pub fn mode_label(attach: Option<&str>) -> String {
    match attach {
        Some(s) => format!("mirror -> session '{s}'"),
        None => "multiplex -> session picker".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_accepts_localhost_only() {
        assert!(is_loopback("127.0.0.1".parse().unwrap()));
        assert!(is_loopback("127.5.5.5".parse().unwrap()));
        assert!(is_loopback("::1".parse().unwrap()));
        assert!(!is_loopback("0.0.0.0".parse().unwrap()));
        assert!(!is_loopback("192.168.1.10".parse().unwrap()));
        assert!(!is_loopback("::".parse().unwrap()));
    }
}
