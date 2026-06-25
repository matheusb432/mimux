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
        .stdout(predicates::str::contains("up"));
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

// ── tls subcommand surface ────────────────────────────────────────────────────

#[test]
fn tls_help_lists_verbs() {
    Command::cargo_bin("xtask")
        .unwrap()
        .args(["tls", "--help"])
        .assert()
        .success()
        .stdout(predicates::str::contains("build-caddy"))
        .stdout(predicates::str::contains("status"))
        .stdout(predicates::str::contains("down"))
        .stdout(predicates::str::contains("up"))
        .stdout(predicates::str::contains("cert"))
        .stdout(predicates::str::contains("ddns-set"))
        .stdout(predicates::str::contains("operator-runbook"));
}

/// `xtask tls status` must exit 3 when the listener probe reports "not listening".
/// We achieve this without a real Caddy or real `ss` by writing a .env that has
/// CADDY_LAN_IP/CADDY_PORT pointing at an address that cannot possibly be listening
/// (loopback port 1 is always unbound), and by injecting a fake `ss` on PATH that
/// prints nothing, so the probe always returns false.
#[test]
fn tls_status_exits_3_when_not_listening() {
    use std::{fs, os::unix::fs::PermissionsExt as _};

    let dir = tempfile::TempDir::new().unwrap();

    // Write a .env the verb can read
    fs::write(
        dir.path().join(".env"),
        "DDNS_DOMAIN=test\nCADDY_PORT=1\nCADDY_LAN_IP=127.0.0.1\n",
    )
    .unwrap();

    // Fake `ss` stub: prints nothing (no listeners).
    let bin_dir = dir.path().join("bin");
    fs::create_dir_all(&bin_dir).unwrap();
    let fake_ss = bin_dir.join("ss");
    fs::write(&fake_ss, "#!/bin/sh\n# fake ss — no output\n").unwrap();
    fs::set_permissions(&fake_ss, fs::Permissions::from_mode(0o755)).unwrap();

    // Prepend our fake bin dir onto PATH so the verb picks up our ss stub.
    let path_env = format!(
        "{}:{}",
        bin_dir.display(),
        std::env::var("PATH").unwrap_or_default()
    );

    Command::cargo_bin("xtask")
        .unwrap()
        .args(["tls", "status"])
        // Override HOME so the verb's .env lookup uses the temp dir
        .env("HOME", dir.path())
        .env("PATH", &path_env)
        // Point the verb at our temp root (it derives .env path from repo root at compile time,
        // but status::exec resolves .env from the root — we override via XTASK_ROOT_OVERRIDE).
        .env("XTASK_ROOT_OVERRIDE", dir.path())
        .assert()
        .code(3);
}

#[test]
fn tls_build_caddy_help() {
    Command::cargo_bin("xtask")
        .unwrap()
        .args(["tls", "build-caddy", "--help"])
        .assert()
        .success();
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

#[test]
fn tls_cert_help_exposes_prod_flag() {
    Command::cargo_bin("xtask")
        .unwrap()
        .args(["tls", "cert", "--help"])
        .assert()
        .success()
        .stdout(predicates::str::contains("--prod"));
}

/// Staging is the default: `tls cert` with no flags must NOT fail with a clap
/// "required arguments were not provided" error. The command will fail (no caddy binary
/// in the temp dir), but the failure must be a runtime error, not an arg-parse error
/// demanding --prod.
#[test]
fn tls_cert_staging_is_default_arg_surface() {
    use std::fs;

    let dir = tempfile::TempDir::new().unwrap();
    // Provide DDNS_DOMAIN so exec() passes its fail-fast validation and reaches
    // resolve_caddy (which will fail with "caddy not built", NOT "required").
    fs::write(
        dir.path().join(".env"),
        "DDNS_DOMAIN=test\nCADDY_PORT=8443\nCADDY_LAN_IP=127.0.0.1\n",
    )
    .unwrap();

    let out = Command::cargo_bin("xtask")
        .unwrap()
        .args(["tls", "cert"])
        .env("XTASK_ROOT_OVERRIDE", dir.path())
        .output()
        .unwrap();

    assert!(!out.status.success(), "expected failure (no caddy binary)");
    let stderr = String::from_utf8_lossy(&out.stderr);
    // If clap considered --prod required, stderr would contain this exact phrasing.
    assert!(
        !stderr.contains("the following required arguments were not provided"),
        "--prod must be optional (staging is the default); got stderr:\n{stderr}"
    );
}

/// `--prod` is accepted as a flag (no value required).
#[test]
fn tls_cert_prod_flag_is_accepted() {
    // xtask tls cert --prod will fail (no .env etc.) but must NOT fail with
    // "unexpected argument" — the flag itself must be recognised by clap.
    let out = Command::cargo_bin("xtask")
        .unwrap()
        .args(["tls", "cert", "--prod"])
        .output()
        .unwrap();
    // Fail with an app-level error, not a clap "unexpected argument" error.
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        !stderr.contains("unexpected argument"),
        "--prod should be a recognised flag, got stderr:\n{stderr}"
    );
}

#[test]
fn tls_ddns_set_help_exposes_ip_flag() {
    Command::cargo_bin("xtask")
        .unwrap()
        .args(["tls", "ddns-set", "--help"])
        .assert()
        .success()
        .stdout(predicates::str::contains("--ip"));
}

#[test]
fn tls_operator_runbook_help() {
    Command::cargo_bin("xtask")
        .unwrap()
        .args(["tls", "operator-runbook", "--help"])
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
fn agent_help_lists_shim() {
    Command::cargo_bin("xtask")
        .unwrap()
        .args(["agent", "--help"])
        .assert()
        .success()
        .stdout(predicates::str::contains("shim"));
}

#[test]
fn agent_shim_help_exposes_session_flag() {
    Command::cargo_bin("xtask")
        .unwrap()
        .args(["agent", "shim", "--help"])
        .assert()
        .success()
        .stdout(predicates::str::contains("--session"));
}

#[test]
fn agent_shim_requires_session_flag() {
    Command::cargo_bin("xtask")
        .unwrap()
        .args(["agent", "shim"])
        .assert()
        .failure()
        .stderr(predicates::str::contains("--session").or(predicates::str::contains("required")));
}

/// Trailing args after `--` (including flags like `--verbose`) must be captured as the
/// agent command, not rejected by clap as unknown xtask flags.
///
/// Hermetic seams: `XTASK_ROOT_OVERRIDE` → temp dir (no writes to `.run/sessions/`);
/// `CLAUDE_HOME` → empty temp dir (no real transcripts ever found);
/// `SAPP_SHIM_DISCOVER_TIMEOUT_SECS=1` (returns in ~1s, not 20s).
#[test]
fn agent_shim_captures_trailing_args_with_flags() {
    let run_root = tempfile::TempDir::new().unwrap();
    let claude_home = tempfile::TempDir::new().unwrap();

    // `--session` is required; `false` exits 1 immediately; the watcher will find no
    // transcript in the empty claude_home and give up after 1 s. The assertion is that
    // clap accepted `--verbose` as part of agent_cmd rather than rejecting it.
    let out = Command::cargo_bin("xtask")
        .unwrap()
        .args([
            "agent",
            "shim",
            "--session",
            "test",
            "--",
            "false",
            "--verbose",
        ])
        .env("XTASK_ROOT_OVERRIDE", run_root.path())
        .env("CLAUDE_HOME", claude_home.path())
        .env("SAPP_SHIM_DISCOVER_TIMEOUT_SECS", "1")
        .output()
        .unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        !stderr.contains("unexpected argument '--verbose'"),
        "trailing args after -- must be captured as agent_cmd, not rejected by clap;\
         \ngot stderr:\n{stderr}",
    );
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

// ── up verb surface ───────────────────────────────────────────────────────────

/// `xtask --help` must list `up`.
#[test]
fn help_lists_up() {
    Command::cargo_bin("xtask")
        .unwrap()
        .arg("--help")
        .assert()
        .success()
        .stdout(predicates::str::contains("up"));
}

/// `xtask up --help` must succeed (clap recognises the verb).
#[test]
fn up_help_succeeds() {
    Command::cargo_bin("xtask")
        .unwrap()
        .args(["up", "--help"])
        .assert()
        .success();
}
