use std::{io::Read as _, path::Path, process::Stdio, time::Duration};

use anyhow::{Result, bail};
use clap::Subcommand;
use wait_timeout::ChildExt as _;

pub mod down;
pub mod status;
pub mod up;

pub(super) const HTTPS_PORT: u16 = 443;

pub(super) type RunServe<'a> = dyn Fn(&[String]) -> Result<(bool, String)> + 'a;

#[derive(Subcommand)]
pub enum TlsCommand {
    /// Expose mimux-server on the tailnet.
    Up,
    /// Stop the HTTPS proxy.
    Down,
    /// Report whether the tailnet HTTPS proxy is active.
    Status,
}

#[derive(clap::Args)]
pub struct TlsArgs {
    #[command(subcommand)]
    pub command: TlsCommand,
}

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

// Certificate provisioning can stall when tailnet HTTPS is disabled.
const SERVE_TIMEOUT: Duration = Duration::from_secs(25);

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
