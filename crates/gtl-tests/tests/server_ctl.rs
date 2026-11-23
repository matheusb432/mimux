#![cfg(target_os = "linux")]

use anyhow::Result;
use assert_cmd::Command;
use gtl_wire::doctor::{CheckStatus, DoctorReport};
use predicates::prelude::*;

use crate::common;

fn gtl(arguments: &[&str]) -> Command {
    let mut command = Command::new(common::cli_binary());
    command.args(arguments);
    command
}

#[test]
fn lifecycle_verbs_point_at_mimux() -> Result<()> {
    let _server = common::ServerHarness::start(None, None)?;
    let help = String::from_utf8(
        gtl(&["server", "--help"])
            .assert()
            .success()
            .get_output()
            .stdout
            .clone(),
    )?;
    for verb in ["install", "uninstall", "start", "stop", "restart", "status"] {
        assert!(help.contains(verb), "{help}");
    }
    for verb in ["install", "start", "restart"] {
        gtl(&["server", verb])
            .assert()
            .code(3)
            .stdout("")
            .stderr(predicate::str::contains("mimux up"));
    }
    for verb in ["uninstall", "stop"] {
        gtl(&["server", verb])
            .assert()
            .code(3)
            .stdout("")
            .stderr(predicate::str::contains("mimux down"));
    }
    Ok(())
}

#[test]
fn status_and_doctor_report_the_git_module_through_its_socket() -> Result<()> {
    let _server = common::ServerHarness::start(None, None)?;
    let endpoint = mimux_local_transport::LocalEndpoint::for_port(
        mimux_local_transport::ConfiguredServerPort::DEFAULT,
    )?;
    gtl(&["server", "status"])
        .assert()
        .success()
        .stderr("")
        .stdout(
            predicate::str::contains("health: serving").and(predicate::str::contains(format!(
                "endpoint: {}",
                endpoint.path().display()
            ))),
        );
    let output = gtl(&["doctor", "--json"])
        .assert()
        .success()
        .stderr("")
        .get_output()
        .stdout
        .clone();
    let report: DoctorReport = serde_json::from_slice(&output)?;
    let module = report
        .checks
        .iter()
        .find(|check| check.name == "git module")
        .ok_or_else(|| anyhow::anyhow!("doctor reports no git module"))?;
    assert_eq!(module.status, CheckStatus::Pass, "{report:?}");
    Ok(())
}

#[test]
fn the_port_flag_reaches_only_the_instance_it_names() -> Result<()> {
    let _server = common::ServerHarness::start(None, None)?;
    gtl(&["--port", "7683", "server", "status"])
        .assert()
        .success()
        .stdout(
            predicate::str::contains("health: unavailable")
                .and(predicate::str::contains("no mimux server on port 7683: ")),
        );
    Ok(())
}

#[test]
fn status_and_doctor_report_an_unreachable_git_module() -> Result<()> {
    let data_root = tempfile::tempdir()?;
    let unreachable = |command: &mut Command| {
        command.env("MIMUX_RUNTIME_DIR", data_root.path());
    };
    let mut status = gtl(&["server", "status"]);
    unreachable(&mut status);
    status
        .assert()
        .success()
        .stdout(predicate::str::contains("health: unavailable"));
    let mut doctor = gtl(&["doctor"]);
    unreachable(&mut doctor);
    doctor.assert().code(1).stdout(
        predicate::str::contains("FAIL :: git module").and(predicate::str::contains("mimux up")),
    );
    Ok(())
}
