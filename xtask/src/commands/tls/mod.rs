// Tls subcommand group — migrates scripts/build-caddy.sh, scripts/caddy-status.sh,
// scripts/caddy-down.sh, scripts/caddy-up.sh, scripts/cert.sh, scripts/cert-unix.sh,
// scripts/ddns-set.sh, scripts/operator-runbook.sh, scripts/operator-runbook.lib.sh.
use std::path::Path;

use anyhow::Result;
use clap::Subcommand;

pub mod build_caddy;
pub mod cert;
pub mod ddns;
pub mod down;
pub mod runbook;
pub mod status;
pub mod up;

/// TLS / Caddy management verbs.
#[derive(Subcommand)]
pub enum TlsCommand {
    /// Build Caddy from source via xcaddy with the pinned DDNS module.
    BuildCaddy,
    /// Assert that Caddy is listening on CADDY_LAN_IP:CADDY_PORT; exits 3 when not.
    Status,
    /// Stop the Caddy process gracefully; falls back to pidfile + SIGTERM/SIGKILL.
    Down,
    /// Start (or reload) Caddy as the LAN HTTPS reverse proxy for sapp-serve.
    Up,
    /// Obtain a TLS certificate via ACME DNS-01 challenge (staging by default; `--prod` for
    /// production).
    Cert {
        /// Use the production Let's Encrypt CA instead of staging.
        #[arg(long)]
        prod: bool,
    },
    /// Point the DDNS A-record at an IP (default: CADDY_LAN_IP from .env).
    DdnsSet {
        /// Override the IP address; defaults to CADDY_LAN_IP from .env.
        #[arg(long)]
        ip: Option<String>,
    },
    /// Render the personal Phase 1 operator runbook (live .env secrets) into gitignored secrets/.
    OperatorRunbook,
}

/// Arguments wrapper for the `tls` subcommand group.
#[derive(clap::Args)]
pub struct TlsArgs {
    #[command(subcommand)]
    pub command: TlsCommand,
}

/// Dispatch a `TlsCommand` to its handler.
///
/// Returns `Ok(())` for normal exit-0 outcomes.
/// For `Status` when Caddy is not listening, the caller should exit with code 3;
/// `run` propagates this by returning a special `Err` tagged with `exit_code = 3` — but
/// since we need to exit 3 (not 1), we handle that inside `dispatch` by calling
/// `std::process::exit(3)` directly so the exit code is exact.
pub fn dispatch(args: TlsArgs, root: &Path) -> Result<()> {
    match args.command {
        TlsCommand::BuildCaddy => build_caddy::exec(root),
        TlsCommand::Status => match status::exec(root)? {
            status::ExitCode::Ok => Ok(()),
            status::ExitCode::NotListening => {
                std::process::exit(3);
            }
        },
        TlsCommand::Down => down::exec(root),
        TlsCommand::Up => up::exec(root),
        TlsCommand::Cert { prod } => cert::exec(root, prod),
        TlsCommand::DdnsSet { ip } => ddns::exec(root, ip),
        TlsCommand::OperatorRunbook => runbook::exec(root),
    }
}
