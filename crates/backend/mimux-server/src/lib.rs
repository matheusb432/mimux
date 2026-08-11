//! Server implementation shared by the `mimux-server` process root and integration tests.

pub mod cli;
pub mod http;
pub mod mux;
pub mod ops;
pub mod paths;
pub mod picker;
pub mod state;
pub mod stream;

use std::net::IpAddr;

pub use mimux_infra::pty::ChildSpec;
pub use stream::ECHO_TERM;

/// Builds the complete `OpenAPI` document from the application HTTP route registry.
#[must_use]
pub fn openapi_document() -> utoipa::openapi::OpenApi {
    http::openapi_document()
}

/// Builds the fallback child that reenters the configured picker.
///
/// # Examples
///
/// ```
/// use mimux_server::{build_fallback_child, cli::MultiplexerKind};
///
/// let spec = build_fallback_child("mimux-server", Some(MultiplexerKind::Tmux), Some("work"));
/// assert_eq!(spec.args, ["--mux", "tmux", "pick", "--attach", "work"]);
/// ```
#[must_use]
pub fn build_fallback_child(
    self_exe: &str,
    resolved_mux: Option<cli::MultiplexerKind>,
    attach: Option<&str>,
) -> ChildSpec {
    let mut args = Vec::new();
    if let Some(mux) = resolved_mux {
        args.extend(["--mux".to_owned(), mux.as_str().to_owned()]);
    } else {
        args.push("--hermetic".to_owned());
    }
    args.push("pick".to_owned());
    if let Some(session) = attach {
        args.extend(["--attach".to_owned(), session.to_owned()]);
    }
    ChildSpec {
        program: self_exe.to_owned(),
        args,
    }
}

/// Returns whether an address belongs to the IP loopback range.
pub fn is_loopback(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback(),
        IpAddr::V6(v6) => v6.is_loopback(),
    }
}

/// Formats the fallback stream mode for the startup line.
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

    #[test]
    fn fallback_child_reenters_the_selected_picker() {
        let spec = build_fallback_child(
            "/bin/mimux-server",
            Some(crate::cli::MultiplexerKind::Tmux),
            Some("self"),
        );

        assert_eq!(spec.program, "/bin/mimux-server");
        assert_eq!(spec.args, ["--mux", "tmux", "pick", "--attach", "self"]);
    }

    #[test]
    fn null_fallback_does_not_select_the_operational_default() {
        let spec = build_fallback_child("/bin/mimux-server", None, None);

        assert_eq!(spec.program, "/bin/mimux-server");
        assert_eq!(spec.args, ["--hermetic", "pick"]);
    }
}
