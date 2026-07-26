//! Arg-surface tests: build the binary and assert the verb surface clap derives. Add a case
//! per real verb, and assert the *message* on conflicts (`contains("cannot be used with")`),
//! not a bare exit-2 (exit 2 also fires on an unknown subcommand). See rust-tests /
//! rust-cli-tooling.

use assert_cmd::Command;
use predicates::prelude::*;

#[test]
fn help_lists_the_verb_surface() {
    Command::cargo_bin("xtask")
        .unwrap()
        .arg("--help")
        .assert()
        .success()
        .stdout(predicates::str::contains("bootstrap"))
        .stdout(predicates::str::contains("tls"))
        .stdout(predicates::str::contains("ship"));
}

#[test]
fn bootstrap_is_a_known_verb() {
    Command::cargo_bin("xtask")
        .unwrap()
        .args(["bootstrap", "--help"])
        .assert()
        .success();
}

#[test]
fn unknown_verb_is_rejected() {
    Command::cargo_bin("xtask")
        .unwrap()
        .arg("definitely-not-a-verb")
        .assert()
        .failure()
        .stderr(
            predicates::str::contains("unrecognized subcommand")
                .or(predicates::str::contains("unexpected argument")),
        );
}

// ── test-browser surface ──────────────────────────────────────────────────────

/// `xtask --help` must list `test-browser`.
#[test]
fn help_lists_test_browser() {
    Command::cargo_bin("xtask")
        .unwrap()
        .arg("--help")
        .assert()
        .success()
        .stdout(predicates::str::contains("test-browser"));
}

/// `xtask test-browser --help` must succeed (clap recognises the verb).
#[test]
fn test_browser_help_succeeds() {
    Command::cargo_bin("xtask")
        .unwrap()
        .args(["test-browser", "--help"])
        .assert()
        .success();
}

// ── check-structure surface ───────────────────────────────────────────────────

/// `xtask --help` must list `check-structure`.
#[test]
fn help_lists_check_structure() {
    Command::cargo_bin("xtask")
        .unwrap()
        .arg("--help")
        .assert()
        .success()
        .stdout(predicates::str::contains("check-structure"));
}

/// `xtask check-structure --help` must succeed (clap recognises the verb).
#[test]
fn check_structure_help_succeeds() {
    Command::cargo_bin("xtask")
        .unwrap()
        .args(["check-structure", "--help"])
        .assert()
        .success();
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
            "backend crates may depend only on application, infra, models, wire, or backend crates",
        ));
}

// ── tls subcommand surface ────────────────────────────────────────────────────

#[test]
fn tls_help_lists_verbs() {
    Command::cargo_bin("xtask")
        .unwrap()
        .args(["tls", "--help"])
        .assert()
        .success()
        .stdout(predicates::str::contains("up"))
        .stdout(predicates::str::contains("down"))
        .stdout(predicates::str::contains("status"))
        // The retired Caddy/DDNS verbs must be gone.
        .stdout(predicates::str::contains("build-caddy").not())
        .stdout(predicates::str::contains("ddns-set").not());
}

/// `xtask tls status` must exit 3 when `tailscale serve` exposes nothing.
/// Hermetic: a fake `tailscale` stub on PATH prints `{}` for `serve status --json`,
/// so no HTTPS handler is active and the verb must exit 3 (no live tailnet needed).
#[test]
fn tls_status_exits_3_when_not_serving() {
    use std::{fs, os::unix::fs::PermissionsExt as _};

    let dir = tempfile::TempDir::new().unwrap();

    let bin_dir = dir.path().join("bin");
    fs::create_dir_all(&bin_dir).unwrap();
    let fake_ts = bin_dir.join("tailscale");
    // Idle serve config is `{}` → serve_active_on_port(443) == false → exit 3.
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
fn tls_status_help() {
    Command::cargo_bin("xtask")
        .unwrap()
        .args(["tls", "status", "--help"])
        .assert()
        .success();
}

#[test]
fn tls_down_help() {
    Command::cargo_bin("xtask")
        .unwrap()
        .args(["tls", "down", "--help"])
        .assert()
        .success();
}

#[test]
fn tls_up_help() {
    Command::cargo_bin("xtask")
        .unwrap()
        .args(["tls", "up", "--help"])
        .assert()
        .success();
}

// ── agent subcommand surface ──────────────────────────────────────────────────

#[test]
fn agent_help_lists_codex_profile() {
    Command::cargo_bin("xtask")
        .unwrap()
        .args(["agent", "--help"])
        .assert()
        .success()
        .stdout(predicates::str::contains("codex-profile"));
}

#[test]
fn agent_codex_profile_help() {
    Command::cargo_bin("xtask")
        .unwrap()
        .args(["agent", "codex-profile", "--help"])
        .assert()
        .success();
}

#[test]
fn agent_codex_profile_fails_without_config_toml() {
    let dir = tempfile::TempDir::new().unwrap();
    Command::cargo_bin("xtask")
        .unwrap()
        .args(["agent", "codex-profile"])
        .env("CODEX_HOME", dir.path())
        .assert()
        .failure();
}

#[test]
fn agent_codex_profile_writes_overlay() {
    let dir = tempfile::TempDir::new().unwrap();
    std::fs::write(dir.path().join("config.toml"), "model = \"gpt-5.5\"\n").unwrap();
    Command::cargo_bin("xtask")
        .unwrap()
        .args(["agent", "codex-profile"])
        .env("CODEX_HOME", dir.path())
        .assert()
        .success();
    let overlay = std::fs::read_to_string(dir.path().join("phone.config.toml")).unwrap();
    assert!(overlay.contains("approval_policy = \"on-request\""));
}

// ── test verb surface ─────────────────────────────────────────────────────────

/// `xtask --help` must list `test`.
#[test]
fn help_lists_test() {
    Command::cargo_bin("xtask")
        .unwrap()
        .arg("--help")
        .assert()
        .success()
        .stdout(predicates::str::contains("test"));
}

/// `xtask test --help` must succeed (clap recognises the verb) and show the flag matrix.
#[test]
fn test_help_succeeds() {
    Command::cargo_bin("xtask")
        .unwrap()
        .args(["test", "--help"])
        .assert()
        .success()
        .stdout(predicates::str::contains("--e2e"))
        .stdout(predicates::str::contains("--all"))
        .stdout(predicates::str::contains("--verbose"));
}

/// `--e2e` and `--all` are mutually exclusive (cli-just-automation §5).
#[test]
fn test_e2e_and_all_conflict() {
    Command::cargo_bin("xtask")
        .unwrap()
        .args(["test", "--e2e", "--all"])
        .assert()
        .failure()
        .stderr(predicates::str::contains("cannot be used with"));
}

// ── ship verb surface ─────────────────────────────────────────────────────────

/// `xtask --help` must list `ship`.
#[test]
fn help_lists_ship() {
    Command::cargo_bin("xtask")
        .unwrap()
        .arg("--help")
        .assert()
        .success()
        .stdout(predicates::str::contains("ship"));
}

/// `xtask ship --help` must succeed (clap recognises the verb) and show `--force`.
#[test]
fn ship_help_succeeds() {
    Command::cargo_bin("xtask")
        .unwrap()
        .args(["ship", "--help"])
        .assert()
        .success()
        .stdout(predicates::str::contains("-f, --force"));
}
