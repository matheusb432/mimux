//! Pure, side-effect-free logic for sapp-serve, unit-tested in isolation
//! (mirrors the repo's psmux-pick.lib.ps1 / up.lib.ps1 split). main.rs owns the
//! actual sockets, pty, and process spawning.

// Wire-protocol types live in the shared `wire` crate (also used by the client).
// Re-exported as `event` so all existing `crate::event::*` / `sapp_serve::event::*`
// paths keep resolving unchanged.
pub use ::wire as event;
pub mod adapter;
pub mod hub;
pub mod tail;
pub mod sessions;
pub mod input;

use std::net::IpAddr;

/// The command sapp-serve runs as the pty child, per mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChildSpec {
    pub program: String,
    pub args: Vec<String>,
}

/// Decide the child command.
/// - mirror (`attach = Some(session)`): attach-or-create that one psmux session,
///   exactly as ttyd did in mirror mode.
/// - multiplex (`attach = None`): run the picker; each browser connection gets
///   its own picker loop, so two tabs can drive two sessions independently.
pub fn build_child(attach: Option<&str>, pick: &str, conf: &str, psmux: &str) -> ChildSpec {
    match attach {
        Some(session) => ChildSpec {
            program: psmux.to_string(),
            args: vec![
                "-f".into(),
                conf.into(),
                "new".into(),
                "-A".into(),
                "-s".into(),
                session.into(),
            ],
        },
        None => ChildSpec {
            program: "pwsh".to_string(),
            args: vec!["-NoProfile".into(), "-File".into(), pick.into()],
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

#[derive(serde::Deserialize)]
struct Control {
    #[serde(rename = "type")]
    kind: String,
    cols: u16,
    rows: u16,
}

/// Parse a client control frame. Returns `Some((cols, rows))` for a resize.
pub fn parse_resize(text: &str) -> Option<(u16, u16)> {
    let c: Control = serde_json::from_str(text).ok()?;
    if c.kind == "resize" && c.cols > 0 && c.rows > 0 {
        Some((c.cols, c.rows))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multiplex_runs_the_picker() {
        let c = build_child(None, "scripts/psmux-pick.ps1", "config/psmux.conf", "psmux");
        assert_eq!(c.program, "pwsh");
        assert_eq!(c.args, vec!["-NoProfile", "-File", "scripts/psmux-pick.ps1"]);
    }

    #[test]
    fn mirror_attaches_one_session() {
        let c = build_child(Some("self"), "pick.ps1", "config/psmux.conf", "psmux");
        assert_eq!(c.program, "psmux");
        assert_eq!(
            c.args,
            vec!["-f", "config/psmux.conf", "new", "-A", "-s", "self"]
        );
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
        assert_eq!(parse_resize(r#"{"type":"resize","cols":0,"rows":30}"#), None);
        assert_eq!(parse_resize("not json"), None);
        assert_eq!(parse_resize(""), None);
    }
}
