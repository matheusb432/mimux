//! Pure, side-effect-free logic for sapp-serve, unit-tested in isolation.
//! main.rs owns the actual sockets, pty, and process spawning.

// Wire-protocol types live in the shared `wire` crate (also used by the client).
// Re-exported as `event` so all existing `crate::event::*` / `sapp_serve::event::*`
// paths keep resolving unchanged.
pub use ::wire as event;
pub mod adapter;
pub mod cli;
pub mod hub;
pub mod input;
pub mod mux;
pub mod ops;
pub mod picker;
pub mod pty;
pub mod sessions;
pub mod tail;

use std::net::IpAddr;

/// The command sapp-serve runs as the pty child, per mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChildSpec {
    pub program: String,
    pub args: Vec<String>,
}

/// Decide the child command.
/// - mirror (`attach = Some(session)`): `zellij attach <session> --create`.
/// - multiplex (`attach = None`): re-exec ourselves as the interactive picker; each browser
///   connection gets its own picker loop.
pub fn build_child(attach: Option<&str>, self_exe: &str, zellij: &str) -> ChildSpec {
    match attach {
        Some(session) => ChildSpec {
            program: zellij.to_string(),
            args: vec!["attach".into(), session.into(), "--create".into()],
        },
        None => ChildSpec {
            program: self_exe.to_string(),
            args: vec!["pick".into()],
        },
    }
}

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

/// Parse a client control frame. Returns `Some((cols, rows))` for a non-zero
/// `resize`, decoding through the shared [`event::ClientMsg`] vocabulary so the
/// terminal handler and the rich handler agree on one wire schema.
pub fn parse_resize(text: &str) -> Option<(u16, u16)> {
    match serde_json::from_str::<event::ClientMsg>(text).ok()? {
        event::ClientMsg::Resize { cols, rows } if cols > 0 && rows > 0 => Some((cols, rows)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multiplex_runs_self_pick() {
        let c = build_child(None, "/bin/sapp-serve", "zellij");
        assert_eq!(c.program, "/bin/sapp-serve");
        assert_eq!(c.args, vec!["pick"]);
    }

    #[test]
    fn mirror_attaches_or_creates_one_zellij_session() {
        let c = build_child(Some("self"), "/bin/sapp-serve", "zellij");
        assert_eq!(c.program, "zellij");
        assert_eq!(c.args, vec!["attach", "self", "--create"]);
    }

    #[test]
    fn loopback_accepts_localhost_only() {
        assert!(is_loopback("127.0.0.1".parse().unwrap()));
        assert!(is_loopback("127.5.5.5".parse().unwrap()));
        assert!(is_loopback("::1".parse().unwrap()));
        assert!(!is_loopback("0.0.0.0".parse().unwrap()));
        assert!(!is_loopback("192.168.1.10".parse().unwrap()));
        assert!(!is_loopback("::".parse().unwrap()));
    }

    #[test]
    fn resize_parses_valid_control() {
        assert_eq!(
            parse_resize(r#"{"type":"resize","cols":120,"rows":30}"#),
            Some((120, 30))
        );
    }

    #[test]
    fn resize_rejects_other_frames() {
        assert_eq!(parse_resize(r#"{"type":"ping","cols":1,"rows":1}"#), None);
        assert_eq!(
            parse_resize(r#"{"type":"resize","cols":0,"rows":30}"#),
            None
        );
        assert_eq!(parse_resize("not json"), None);
        assert_eq!(parse_resize(""), None);
    }
}
