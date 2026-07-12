//! Command-line surface for `xtask`. clap derives `--help` from these doc comments,
//! so they are the single source of truth for the verb documentation. Add each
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
    /// Enforce the shallow domain/application layout and reject framework or I/O
    /// dependencies in those layers.
    CheckStructure,
    /// Browser smoke tests: idempotent npm/playwright-chromium install (flake-guard retry),
    /// then `tsc --noEmit` + typed Playwright Test specs. The real browser run is the
    /// certification boundary — run `just test --e2e` manually to certify.
    TestBrowser,
    /// Tailnet HTTPS management via `tailscale serve`: up, down, status.
    Tls(TlsArgs),
    /// Agent-stack management: codex-profile.
    Agent(AgentArgs),
    /// The canonical test matrix: fast quiet gate by default, `--e2e` for browser smokes
    /// only, `--all` for the gate plus browser smokes, `--verbose` for full tool logs
    /// (composes with any scope).
    Test(TestArgs),
    /// Ship locally: preflight, full test gate, release rebuild of both
    /// halves, `tailscale serve` HTTPS proxy, tailnet-URL smoke.
    Ship(ShipArgs),
    /// Dev run: debug trunk build of the client, then `sapp-serve --hermetic`
    /// in the foreground (scratch state under .run/dev-state, null
    /// zellij/loom adapters). Ctrl-C stops it.
    Up(UpArgs),
    /// Regenerate the embedded terminal webfont CSS (`crates/client/maple-mono.css`): subset
    /// Maple Mono Regular (400) + Medium (500) to the console codepoint ranges, woff2-encode,
    /// and base64-embed. Needs `uv` (fetches fonttools on demand) and the Maple Mono TTFs under
    /// ~/.local/share/fonts/dotfiles. Forwarded by `just update`.
    UpdateFonts,
    /// Compile the client's Tailwind input stylesheet to `styles/generated.css`,
    /// provisioning the pinned standalone Tailwind v4 CLI on first use. Run by the
    /// Trunk `pre_build` hook (replaces the retired stylance CLI).
    Tailwind,
}

/// Flags for `test`.
#[derive(clap::Args)]
pub struct TestArgs {
    /// Browser e2e smokes only (`just serve test-browser`). Conflicts with `--all`.
    #[arg(long, conflicts_with = "all")]
    pub e2e: bool,
    /// The default gate plus browser e2e smokes. Conflicts with `--e2e`.
    #[arg(long, conflicts_with = "e2e")]
    pub all: bool,
    /// Full tool logs (drops `--quiet`, adds `-- --nocapture`) instead of the terse
    /// default; composes with the default gate, `--e2e`, or `--all`.
    #[arg(long)]
    pub verbose: bool,
}

/// Flags for `ship`.
#[derive(clap::Args)]
pub struct ShipArgs {
    /// Skip only the test preflight; release build, tls bring-up, and the
    /// HTTPS smoke still run.
    #[arg(short = 'f', long)]
    pub force: bool,
}

/// Flags for `up`.
#[derive(clap::Args)]
pub struct UpArgs {
    /// Build and run both halves in release mode (still hermetic, still foreground).
    #[arg(short = 'r', long)]
    pub release: bool,
}
