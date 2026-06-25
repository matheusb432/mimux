//! Command-line surface for `xtask`. clap derives `--help` from these doc comments,
//! so they are the single source of truth for the verb documentation (ADR-0002). Add each
//! new automation verb here as a `Command` arm; let clap validate, don't hand-roll guards.

use clap::{Parser, Subcommand};

use crate::commands::{agent::AgentArgs, tls::TlsArgs};

/// xtask — this repo's embedded dev/release automation (xtask).
#[derive(Parser)]
#[command(version, about = "this repo's embedded dev/release automation (xtask)")]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

/// The verb surface. Each arm is one automation task its justfile recipe forwards into
/// (`cargo run -p xtask -- <verb>`). Express mutually-exclusive flags with clap's
/// `conflicts_with` (see the commented `--all` example), never a runtime `if a && b`.
#[derive(Subcommand)]
pub enum Command {
    /// One-time dev-host setup that runs *after* the toolchain exists (deps, installs, links).
    /// The toolchain install itself stays in `bootstrap.sh` — see that file.
    Bootstrap,
    /// Browser smoke tests: idempotent npm/playwright-chromium install (flake-guard retry),
    /// then `node r2-app.mjs` + `node r3-app.mjs`. Migrates
    /// `tests/browser/install-and-smoke.sh`. The real browser run is the certification
    /// boundary — run `just test-browser` manually to certify.
    TestBrowser,
    /// TLS / Caddy management: build-caddy, up, down, status, cert, ddns-set, operator-runbook.
    Tls(TlsArgs),
    /// Agent-stack management: codex-profile, shim.
    Agent(AgentArgs),
    /// Preflight + bring the full environment up: xtask tests, server tests, Caddy TLS,
    /// DDNS, production cert, sapp-serve rebuild, smoke. Migrates `scripts/up.sh`.
    Up,
}
