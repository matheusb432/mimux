//! `tls` verb group — expose `sapp-serve` on the tailnet via `tailscale serve`.
//!
//! The facade owns the process seam (`run_tailscale`, `tailscale_json`) shared by
//! the `up`/`down`/`status` children and the `HTTPS_PORT` they all serve on. The
//! former Caddy + `DDNS` layer (`build-caddy`/`cert`/`ddns-set`/`operator-runbook`)
//! is retired; pure `tailscale` JSON/arg logic lives in [`crate::tailscale`].
use std::{io::Read as _, path::Path, process::Stdio, time::Duration};

use anyhow::{Result, bail};
use clap::Subcommand;
use wait_timeout::ChildExt as _;

pub mod down;
pub mod status;
pub mod up;

/// HTTPS port the tailnet name serves on. 443 keeps the phone URL suffix-free.
pub(super) const HTTPS_PORT: u16 = 443;

/// Shared serve-runner seam: run `tailscale <args>` -> `(success, combined_output)`.
pub(super) type RunServe<'a> = dyn Fn(&[String]) -> Result<(bool, String)> + 'a;

/// TLS management verbs (backed by `tailscale serve`).
#[derive(Subcommand)]
pub enum TlsCommand {
    /// Expose `sapp-serve` on the tailnet: `tailscale serve --bg --https=443
    /// localhost:<SAPP_PORT>`, provisioning a managed cert for the node's name.
    Up,
    /// Stop the HTTPS proxy via `tailscale serve reset`.
    Down,
    /// Report whether `tailscale serve` exposes HTTPS on the tailnet; exits 3 when not.
    Status,
}

/// Arguments wrapper for the `tls` subcommand group.
#[derive(clap::Args)]
pub struct TlsArgs {
    #[command(subcommand)]
    pub command: TlsCommand,
}

/// Dispatch a `TlsCommand` to its handler.
///
/// `Status` exits 3 (not 1) when `tailscale serve` is not exposing HTTPS, so it
/// calls `std::process::exit(3)` directly to keep the exit code exact.
pub fn dispatch(args: &TlsArgs, root: &Path) -> Result<()> {
    match &args.command {
        TlsCommand::Up => up::exec(root),
        TlsCommand::Down => down::exec(root),
        TlsCommand::Status => match status::exec(root)? {
            status::ExitCode::Ok => Ok(()),
            status::ExitCode::NotServing => std::process::exit(3),
        },
    }
}

/// How long to wait for a `tailscale serve` invocation before giving up.
///
/// A healthy `serve --bg` returns in well under a second; a hang means cert
/// provisioning is stuck — almost always because the tailnet's HTTPS Certificates
/// feature is not enabled — so we fail fast with that hint instead of blocking.
const SERVE_TIMEOUT: Duration = Duration::from_secs(25);

/// Run `tailscale <args>`, returning `(success, combined stdout+stderr)`.
///
/// Shared serve seam for `up`/`down`; the combined output feeds error diagnostics.
/// Bounded by [`SERVE_TIMEOUT`] so a wedged `serve --bg` (unavailable cert) fails
/// fast with an actionable message rather than hanging forever.
pub(super) fn run_tailscale(args: &[String]) -> Result<(bool, String)> {
    let mut child = std::process::Command::new("tailscale")
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;

    let Some(status) = child.wait_timeout(SERVE_TIMEOUT)? else {
        let _ = child.kill();
        let _ = child.wait();
        return Ok((
            false,
            format!(
                "`tailscale {}` did not return within {}s. This usually means the tailnet's \
                 HTTPS Certificates feature is off: enable MagicDNS and \"Enable HTTPS\" at \
                 login.tailscale.com/admin/dns, then retry `just tls up`.",
                args.join(" "),
                SERVE_TIMEOUT.as_secs()
            ),
        ));
    };

    let mut combined = String::new();
    if let Some(mut out) = child.stdout.take() {
        out.read_to_string(&mut combined)?;
    }
    if let Some(mut err) = child.stderr.take() {
        err.read_to_string(&mut combined)?;
    }
    Ok((status.success(), combined))
}

/// Run `tailscale <args>` and return stdout, erroring if the command fails.
///
/// Shared read seam for the `status`/`serve status` JSON queries.
pub(super) fn tailscale_json(args: &[&str]) -> Result<String> {
    let out = std::process::Command::new("tailscale")
        .args(args)
        .output()?;
    if !out.status.success() {
        bail!(
            "`tailscale {}` failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}
