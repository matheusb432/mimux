use gtl_client::{LocalEndpoint, instance};
use gtl_wire::doctor::{Check, CheckStatus, DoctorReport};

use super::server_ctl;
use crate::{ExitCode, cli::DoctorArgs};

pub(crate) fn run(args: &DoctorArgs) -> anyhow::Result<ExitCode> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let report = runtime.block_on(inspect());
    if args.json {
        println!("{}", serde_json::to_string(&report)?);
    } else {
        print!("{}", render_report(&report));
    }
    Ok(if report.failed() {
        ExitCode::Failed
    } else {
        ExitCode::Ok
    })
}

/// Checks this installation and reaches mimux-server's git module through gtl's local socket.
async fn inspect() -> DoctorReport {
    let mut checks = Vec::new();
    checks.push(match std::env::current_exe() {
        Ok(path) => Check::pass(
            "CLI executable",
            format!("{} (version {})", path.display(), env!("CARGO_PKG_VERSION")),
        ),
        Err(error) => Check::fail(
            "CLI executable",
            error.to_string(),
            "Check this installation's executable path.",
        ),
    });
    let endpoint = instance::port_from_environment(None)
        .map_err(|error| error.to_string())
        .and_then(|port| LocalEndpoint::for_port(port).map_err(|error| error.to_string()));
    checks.push(match endpoint {
        Ok(endpoint) => Check::pass("client endpoint", endpoint.path().display().to_string()),
        Err(error) => Check::fail(
            "client endpoint",
            error,
            "Correct --port, MIMUX_PORT, `server.port` in Mimux's configuration, MIMUX_RUNTIME_DIR, and the endpoint directory permissions.",
        ),
    });
    checks.push(match server_ctl::probe_rpc().await {
        Ok(info) if info.server_version == env!("CARGO_PKG_VERSION") => Check::pass(
            "git module",
            format!("Serving, version {}", info.server_version),
        ),
        Ok(info) => Check::fail(
            "git module",
            format!(
                "Serving, server version {} differs from CLI {}",
                if info.server_version.is_empty() {
                    "unknown"
                } else {
                    &info.server_version
                },
                env!("CARGO_PKG_VERSION")
            ),
            "Install matching gtl and mimux-server builds, such as with mimux's `just install`.",
        ),
        Err(error) => Check::fail(
            "git module",
            format!("{error:#}"),
            "Start mimux-server with `mimux up`; `mimux status` and its log report why the git module is not serving.",
        ),
    });
    DoctorReport {
        version: env!("CARGO_PKG_VERSION").into(),
        checks,
    }
}

pub(super) fn render_report(report: &DoctorReport) -> String {
    use std::fmt::Write as _;
    let mut text = String::new();
    for check in &report.checks {
        let badge = match check.status {
            CheckStatus::Pass => "OK",
            CheckStatus::Warning => "WARN",
            CheckStatus::Fail => "FAIL",
        };
        let _ = writeln!(text, "{badge} :: {}", check.name);
        for line in check.detail.lines() {
            let _ = writeln!(text, "  {line}");
        }
        if let Some(action) = &check.action {
            let _ = writeln!(text, "  {action}");
        }
        text.push('\n');
    }
    text
}
