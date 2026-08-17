#![cfg(test)]

use assert_cmd::Command;
use predicates::prelude::*;

fn only_execution_path(root: &std::path::Path) -> std::path::PathBuf {
    let executions = std::fs::read_dir(root.join(".artifacts/xtk-test"))
        .unwrap()
        .filter_map(|entry| {
            let entry = entry.unwrap();
            entry.file_type().unwrap().is_dir().then(|| entry.path())
        })
        .collect::<Vec<_>>();
    assert_eq!(executions.len(), 1);
    executions.into_iter().next().unwrap()
}

fn generate_lockfile(root: &std::path::Path) {
    let status = std::process::Command::new("cargo")
        .args(["generate-lockfile", "--offline"])
        .current_dir(root)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(status.success());
}

#[test]
fn check_structure_reports_forbidden_edge_and_exits_3() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    std::fs::write(
        root.join("Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/backend/worker\", \"crates/frontend/view\"]\n",
    )
    .unwrap();
    for (directory, package) in [
        ("crates/backend/worker", "fixture_backend_worker"),
        ("crates/frontend/view", "fixture_frontend_view"),
    ] {
        let directory = root.join(directory);
        std::fs::create_dir_all(directory.join("src")).unwrap();
        std::fs::write(directory.join("src/lib.rs"), "").unwrap();
        let dependency = if package == "fixture_backend_worker" {
            "\n[dev-dependencies]\nview = { path = \"../../frontend/view\", package = \"fixture_frontend_view\" }\n"
        } else {
            ""
        };
        std::fs::write(
            directory.join("Cargo.toml"),
            format!(
                "[package]\nname = \"{package}\"\nversion = \"0.0.0\"\nedition = \"2024\"\n{dependency}"
            ),
        )
        .unwrap();
    }
    generate_lockfile(root);

    Command::cargo_bin("xtask")
        .unwrap()
        .arg("check-structure")
        .env("XTASK_ROOT_OVERRIDE", root)
        .assert()
        .code(3)
        .stderr(predicates::str::contains("crates/backend/worker"))
        .stderr(predicates::str::contains("crates/frontend/view"))
        .stderr(predicates::str::contains("development"))
        .stderr(predicates::str::contains(
            "backend crates may not depend on frontend crates",
        ));
}

#[test]
fn check_structure_rejects_unclassified_workspace_member() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    std::fs::write(
        root.join("Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"misc/tool\"]\n",
    )
    .unwrap();
    let package = root.join("misc/tool");
    std::fs::create_dir_all(package.join("src")).unwrap();
    std::fs::write(package.join("src/lib.rs"), "").unwrap();
    std::fs::write(
        package.join("Cargo.toml"),
        "[package]\nname = \"fixture_unclassified\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
    )
    .unwrap();
    generate_lockfile(root);

    Command::cargo_bin("xtask")
        .unwrap()
        .arg("check-structure")
        .env("XTASK_ROOT_OVERRIDE", root)
        .assert()
        .code(3)
        .stderr(predicates::str::contains("misc/tool"))
        .stderr(predicates::str::contains(
            "workspace packages must have an architecture role",
        ));
}

#[test]
fn tls_status_exits_3_when_not_serving() {
    use std::{fs, os::unix::fs::PermissionsExt as _};

    let dir = tempfile::TempDir::new().unwrap();

    let bin_dir = dir.path().join("bin");
    fs::create_dir_all(&bin_dir).unwrap();
    let fake_ts = bin_dir.join("tailscale");
    fs::write(&fake_ts, "#!/bin/sh\necho '{}'\n").unwrap();
    fs::set_permissions(&fake_ts, fs::Permissions::from_mode(0o755)).unwrap();

    let path_env = format!(
        "{}:{}",
        bin_dir.display(),
        std::env::var("PATH").unwrap_or_default()
    );

    Command::cargo_bin("xtask")
        .unwrap()
        .args(["tls", "status"])
        .env("PATH", &path_env)
        .env("XTASK_ROOT_OVERRIDE", dir.path())
        .assert()
        .code(3);
}

#[test]
fn test_e2e_and_all_conflict() {
    Command::cargo_bin("xtask")
        .unwrap()
        .args(["test", "--e2e", "--all"])
        .assert()
        .failure()
        .stderr(predicates::str::contains("cannot be used with"));
}

#[test]
fn test_json_emits_one_undecorated_report() {
    use std::{fs, os::unix::fs::PermissionsExt as _};

    let temp = tempfile::tempdir().unwrap();
    let bin = temp.path().join("bin");
    fs::create_dir(&bin).unwrap();
    let cargo = bin.join("cargo");
    fs::write(
        &cargo,
        "#!/bin/sh\nprintf 'cwd=%s\\n' \"$PWD\"\nprintf 'args=%s\\n' \"$*\"\nprintf '%s\\n' 'test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out;'\n",
    )
    .unwrap();
    fs::set_permissions(&cargo, fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );

    Command::cargo_bin("xtask")
        .unwrap()
        .args(["test", "--json"])
        .current_dir(temp.path())
        .env("PATH", path)
        .env("XTASK_ROOT_OVERRIDE", temp.path())
        .assert()
        .success()
        .stdout(predicates::str::contains("\"scope\": \"test\""))
        .stdout(predicates::str::contains("\"status\": \"pass\""))
        .stdout(predicates::str::contains("\"name\": \"workspace\""))
        .stdout(predicates::str::contains("\"name\": \"client\"").not());

    let workspace_log =
        fs::read_to_string(only_execution_path(temp.path()).join("logs/tests/workspace.log"))
            .unwrap();
    assert!(workspace_log.contains(&format!("cwd={}", temp.path().display())));
    assert!(workspace_log.contains("args=test --workspace --exclude mimux-e2e"));
}

#[test]
fn test_e2e_json_counts_nested_browser_tests() {
    use std::{fs, os::unix::fs::PermissionsExt as _};

    let temp = tempfile::tempdir().unwrap();
    let bin = temp.path().join("bin");
    fs::create_dir(&bin).unwrap();
    let cargo = bin.join("cargo");
    fs::write(
        &cargo,
        "#!/bin/sh\nprintf '%s\\n' 'test result: ok. 39 passed; 0 failed; 0 ignored; 0 measured; 3 filtered out;'\n",
    )
    .unwrap();
    fs::set_permissions(&cargo, fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );

    let assert = Command::cargo_bin("xtask")
        .unwrap()
        .args(["test", "--e2e", "--json"])
        .current_dir(temp.path())
        .env("PATH", path)
        .env("XTASK_ROOT_OVERRIDE", temp.path())
        .assert()
        .success();
    let report: serde_json::Value = serde_json::from_slice(&assert.get_output().stdout).unwrap();
    let tests = report["tests"].as_array().unwrap();

    assert_eq!(report["scope"], "e2e");
    assert_eq!(report["status"], "pass");
    assert_eq!(tests.len(), 1);
    assert_eq!(tests[0]["name"], "browser");
    assert_eq!(tests[0]["status"], "pass");
    assert_eq!(tests[0]["summary"], "39 pass");
}

#[test]
fn test_browser_list_uses_the_selected_cargo_harnesses_without_runtime_prerequisites() {
    use std::{fs, os::unix::fs::PermissionsExt as _};

    let temp = tempfile::tempdir().unwrap();
    let bin = temp.path().join("bin");
    let log = temp.path().join("cargo.log");
    fs::create_dir(&bin).unwrap();
    let cargo = bin.join("cargo");
    fs::write(
        &cargo,
        "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"$MIMUX_AUTOMATION_TEST_LOG\"\nprintf '%s_journey: test\\n' \"$MIMUX_BROWSER\"\n",
    )
    .unwrap();
    fs::set_permissions(&cargo, fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );

    Command::cargo_bin("xtask")
        .unwrap()
        .args(["test-browser", "--list"])
        .env("PATH", path)
        .env("XTASK_ROOT_OVERRIDE", temp.path())
        .env("MIMUX_AUTOMATION_TEST_LOG", &log)
        .assert()
        .success()
        .stdout("webkit_journey: test\nchromium_journey: test\n");

    assert_eq!(
        fs::read_to_string(log).unwrap(),
        "test -p mimux-e2e --test browser -- --list --skip pwa_journey::\n\
         test -p mimux-e2e --test browser -- --list pwa_journey::\n"
    );
}

#[test]
fn build_release_builds_frontend_before_backend() {
    use std::{fs, os::unix::fs::PermissionsExt as _};

    let dir = tempfile::TempDir::new().unwrap();
    let bin = dir.path().join("bin");
    let log = dir.path().join("sequence.log");
    fs::create_dir_all(&bin).unwrap();
    fs::create_dir_all(dir.path().join("crates/frontend/mimux-client/dist")).unwrap();

    for executable in [&bin.join("cargo"), &bin.join("trunk")] {
        fs::write(
            executable,
            "#!/bin/sh\nprintf '%s %s\\n' \"$(basename \"$0\")\" \"$*\" >> \"$MIMUX_AUTOMATION_TEST_LOG\"\n",
        )
        .unwrap();
        fs::set_permissions(executable, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let path = format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    );

    Command::cargo_bin("xtask")
        .unwrap()
        .args(["build", "--release"])
        .env("PATH", path)
        .env("XTASK_ROOT_OVERRIDE", dir.path())
        .env("MIMUX_AUTOMATION_TEST_LOG", &log)
        .assert()
        .success();

    assert_eq!(
        fs::read_to_string(log).unwrap(),
        "trunk --config crates/frontend/mimux-client/Trunk.toml build --release\n\
         cargo build --release --manifest-path crates/backend/mimux-server/Cargo.toml\n"
    );
    assert!(
        dir.path()
            .join("crates/frontend/mimux-client/dist/.gitkeep")
            .is_file()
    );
}
