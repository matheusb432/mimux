use anstyle::AnsiColor;
use clap::Args;
use pwf_client::{
    PwfClient,
    doctor::{Check, CheckStatus, DoctorReport},
};

use crate::{console::Console, render::paint, server::MIMUX_UP_COMMAND};

pub(crate) const JSON_ARGUMENT: &str = "json";

#[derive(Args, Debug)]
pub struct Arguments {
    /// Print a machine-readable report; failed checks return exit status 1.
    #[arg(long = JSON_ARGUMENT)]
    json: bool,
}

pub(crate) async fn inspect() -> DoctorReport {
    let mut checks = Vec::new();
    match std::env::current_exe() {
        Ok(cli) => checks.push(Check::pass(
            "CLI executable",
            format!("{} (version {})", cli.display(), env!("CARGO_PKG_VERSION")),
        )),
        Err(error) => checks.push(Check::fail(
            "CLI executable",
            error.to_string(),
            "Check this installation's executable path.",
        )),
    }
    match pwf_client::local_endpoint_path() {
        Ok(path) => checks.push(Check::pass("client endpoint", path.display().to_string())),
        Err(error) => checks.push(Check::fail(
            "client endpoint",
            error.to_string(),
            "Correct --port, MIMUX_PORT, `server.port` in Mimux's configuration, MIMUX_RUNTIME_DIR, the client.toml socket_path, and the endpoint directory permissions.",
        )),
    }
    let health = tokio::time::timeout(std::time::Duration::from_secs(6), async {
        let client = PwfClient::connect_local().await?;
        let health = client.health().await?;
        let module_checks = client.settings().diagnose().await?;
        Ok::<_, anyhow::Error>((health, module_checks))
    })
    .await;
    let (health, module_checks) = match health {
        Ok(Ok((health, module_checks))) => (Ok(Ok(health)), module_checks),
        Ok(Err(error)) => (Ok(Err(error)), Vec::new()),
        Err(elapsed) => (Err(elapsed), Vec::new()),
    };
    checks.push(match health {
        Ok(Ok(health))
            if health.serving && health.version.as_deref() == Some(env!("CARGO_PKG_VERSION")) =>
        {
            Check::pass(
                "RPC",
                format!("Serving, version {}", env!("CARGO_PKG_VERSION")),
            )
        }
        Ok(Ok(health)) => Check::fail(
            "RPC",
            format!(
                "serving: {}, server version: {}",
                health.serving,
                health.version.as_deref().unwrap_or("unknown")
            ),
            &format!(
                "Run `mimux doctor`, which says how to install matching builds of pwf and mimux-server, then `{MIMUX_UP_COMMAND}`."
            ),
        ),
        Ok(Err(error)) => Check::fail(
            "RPC",
            format!("{error:#}"),
            &format!("Resolve the failed checks above, then run `{MIMUX_UP_COMMAND}`."),
        ),
        Err(_) => Check::fail(
            "RPC",
            "Health check timed out after 6 seconds",
            "Inspect mimux-server's log, then restart it with `mimux down` and `mimux up`.",
        ),
    });
    checks.extend(module_checks);
    DoctorReport {
        version: env!("CARGO_PKG_VERSION").into(),
        checks,
    }
}

impl Arguments {
    pub fn render(&self, report: &DoctorReport, console: Console) -> anyhow::Result<String> {
        if self.json {
            Ok(serde_json::to_string(report)?)
        } else {
            Ok(render_report(report, console.color()))
        }
    }
}

pub(crate) fn render_report(report: &DoctorReport, color_on: bool) -> String {
    report
        .checks
        .iter()
        .map(|check| {
            let (status, color) = match check.status {
                CheckStatus::Pass => ("OK", AnsiColor::Green),
                CheckStatus::Warning => ("WARN", AnsiColor::Yellow),
                CheckStatus::Fail => ("FAIL", AnsiColor::Red),
            };
            let mut output = format!("{} :: {}", paint(status, color, color_on), check.name);
            for line in check.detail.lines() {
                output.push_str("\n  ");
                output.push_str(line);
            }
            if let Some(action) = &check.action {
                output.push_str("\n  Action: ");
                output.push_str(&action.replace('\n', "\n    "));
            }
            output
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multiline_details_and_recovery_stay_under_their_check() {
        let report = DoctorReport {
            version: "test".into(),
            checks: vec![Check::fail(
                "service",
                "failed\nrecent log",
                "Restart.\nRetry.",
            )],
        };
        assert_eq!(
            render_report(&report, false),
            "**FAIL** :: service\n  failed\n  recent log\n  Action: Restart.\n    Retry."
        );
    }
}
