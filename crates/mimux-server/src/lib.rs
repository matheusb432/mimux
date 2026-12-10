//! Server implementation shared by the `mimux-server` process root and integration tests.

mod agent_transcripts;
mod agents;
mod app_items;
mod apps;
mod build_delivery;
mod catalog_revisions;
mod claude_usage;
pub mod cli;
mod config_file;
mod connections;
mod data;
mod demand;
mod demo;
mod doctor;
mod file_operations;
mod git_module;
pub mod grpc;
pub mod http;
mod local_socket;
pub mod mux;
mod observability;
pub mod ops;
pub mod paths;
mod phone_card;
mod phone_computer_list;
pub mod picker;
mod power_announcement;
mod process_root;
mod project_module_rows;
mod recent_files;
mod remote_hosts;
mod resource_monitors;
mod retry_delay;
#[cfg(target_os = "linux")]
mod sleep_hold;
pub mod state;
pub mod stream;
mod tailscale_serve;
pub mod tasks_module;
mod terminal_activity;
mod traffic;
mod usage_display;
mod wake_relay_certificates;
mod webtransport;
mod workspace_replication;

use std::net::IpAddr;

pub use http::assets::EmbeddedClient;
pub use mimux_infra::pty::ChildSpec;
pub use process_root::run;
pub use stream::ECHO_TERM;

/// Names the browser client the calling binary serves, for [`run`].
///
/// An optimized binary serves the client build it embeds. A debug binary serves the client build
/// in `$client_directory`, a path relative to its package's directory.
///
/// # Examples
///
/// ```
/// let client: mimux_server::EmbeddedClient = mimux_server::embedded_client!("browser-dist");
/// ```
#[macro_export]
macro_rules! embedded_client {
    ($client_directory:literal) => {{
        #[cfg(debug_assertions)]
        let client = $crate::EmbeddedClient::from_checkout_directory(
            ::std::path::Path::new(::core::env!("CARGO_MANIFEST_DIR")).join($client_directory),
        );
        #[cfg(not(debug_assertions))]
        let client = $crate::EmbeddedClient::from_binary();
        client
    }};
}

/// Builds the child that opens the multiplexer session picker, whose new sessions reach the
/// server instance `instance_port` names.
///
/// # Examples
///
/// ```
/// use mimux_models::{TerminalMultiplexer, terminal::TerminalInstancePort};
/// use mimux_server::build_picker_child;
///
/// let spec = build_picker_child(
///     "mimux-server",
///     Some(TerminalMultiplexer::Tmux),
///     TerminalInstancePort::default(),
/// );
/// assert_eq!(spec.args, ["--mux", "tmux", "pick"]);
/// ```
#[must_use]
pub fn build_picker_child(
    self_exe: &str,
    resolved_mux: Option<mimux_models::TerminalMultiplexer>,
    instance_port: mimux_models::terminal::TerminalInstancePort,
) -> ChildSpec {
    let mut args = Vec::new();
    if let Some(mux) = resolved_mux {
        args.extend(["--mux".to_owned(), mux.as_str().to_owned()]);
    } else {
        args.push("--hermetic".to_owned());
    }
    args.push("pick".to_owned());
    if let Some(port) = instance_port.exported_port() {
        args.extend(["--terminal-instance-port".to_owned(), port.to_string()]);
    }
    ChildSpec {
        program: self_exe.to_owned(),
        args,
    }
}

/// The build this server and the client it embeds came from, which an install build records.
pub(crate) fn build_identity() -> Option<mimux_models::connections::build_identity::BuildIdentity> {
    mimux_models::connections::build_identity::BuildIdentity::from_build_environment(
        option_env!("MIMUX_BUILD_COMMIT"),
        option_env!("MIMUX_BUILD_COMMITTED_AT_UNIX_SECONDS"),
    )
}

/// Returns whether an address belongs to the IP loopback range.
#[must_use]
pub fn is_loopback(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback(),
        IpAddr::V6(v6) => v6.is_loopback(),
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::{connections::ConfiguredServerPort, terminal::TerminalInstancePort};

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
    fn picker_child_reenters_the_selected_multiplexer() {
        let spec = build_picker_child(
            "/bin/mimux-server",
            Some(mimux_models::TerminalMultiplexer::Tmux),
            TerminalInstancePort::default(),
        );

        assert_eq!(spec.program, "/bin/mimux-server");
        assert_eq!(spec.args, ["--mux", "tmux", "pick"]);
    }

    #[test]
    fn picker_child_gives_its_sessions_the_port_its_server_exports() {
        let port = ConfiguredServerPort::try_new(7683).unwrap();
        let spec = build_picker_child(
            "/bin/mimux-server",
            Some(mimux_models::TerminalMultiplexer::HerdrCore),
            TerminalInstancePort::new(port, Some(ConfiguredServerPort::DEFAULT)),
        );

        assert_eq!(
            spec.args,
            [
                "--mux",
                "herdr-core",
                "pick",
                "--terminal-instance-port",
                "7683"
            ]
        );
    }

    #[test]
    fn null_picker_does_not_select_the_operational_default() {
        let spec = build_picker_child("/bin/mimux-server", None, TerminalInstancePort::default());

        assert_eq!(spec.program, "/bin/mimux-server");
        assert_eq!(spec.args, ["--hermetic", "pick"]);
    }
}
