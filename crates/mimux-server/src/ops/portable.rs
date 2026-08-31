use mimux_infra::multiplexer::Multiplexer;

use crate::cli::{MultiplexerKind, UpArgs};

/// Resolves the port from the explicit flag, `MIMUX_PORT`, or 7681, in that order.
pub fn resolve_port(flag: Option<u16>, env: impl Fn(&str) -> Option<String>) -> u16 {
    flag.or_else(|| env("MIMUX_PORT").and_then(|value| value.trim().parse().ok()))
        .unwrap_or(7681)
}

pub fn run_up(_arguments: &UpArgs, _multiplexer: Option<MultiplexerKind>) -> anyhow::Result<()> {
    unsupported("up")
}

pub fn run_down() -> anyhow::Result<()> {
    unsupported("down")
}

pub fn run_status(_multiplexer: &dyn Multiplexer, _json: bool) -> anyhow::Result<()> {
    unsupported("status")
}

fn unsupported<T>(command: &str) -> anyhow::Result<T> {
    anyhow::bail!(
        "`mimux-server {command}` is a Linux development command; use the installed `mimux` lifecycle on this platform"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn port_resolution_remains_available_to_serve_mode() {
        assert_eq!(resolve_port(Some(9000), |_| None), 9000);
        assert_eq!(
            resolve_port(None, |key| (key == "MIMUX_PORT").then(|| "8000".to_owned())),
            8000
        );
        assert_eq!(resolve_port(None, |_| None), 7681);
    }
}
