//! Command-line surface for `xtask`. Clap derives `--help` from these comments.

use clap::{Parser, Subcommand};

use crate::verbs::{agent::AgentArgs, tls::TlsArgs};

/// Repository automation.
#[derive(Parser)]
#[command(version, about = "repository automation")]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

/// Commands forwarded by the root `justfile`.
#[derive(Subcommand)]
pub enum Command {
    /// One-time dev-host setup that runs *after* the toolchain exists (deps, installs, links).
    /// The toolchain install itself stays in `bootstrap.sh` — see that file.
    Bootstrap,
    /// Format Rust (pinned-nightly rustfmt), Leptos `view!` macros (leptosfmt), and
    /// Markdown (rumdl) in place.
    Fmt,
    /// Check every formatter without modifying files; non-zero on drift.
    FmtCheck,
    /// Run clippy across the workspace with warnings denied.
    Lint,
    /// Apply clippy fixes, then format.
    Fix(FixArgs),
    /// Read-only aggregate static gate: formatter checks, clippy `-D warnings`,
    /// check-structure, the `SQLx` cache check, and `ast-grep scan` when
    /// `sgconfig.yml` is present. Runs no tests.
    Check,
    /// Enforce the shallow models/application layout and reject framework or I/O
    /// dependencies in those layers.
    CheckStructure,
    /// Refresh or verify the committed `SQLx` checked-query cache against an
    /// ephemeral migrated `SQLite` database.
    Prepare {
        /// Verify cache drift without rewriting committed metadata.
        #[arg(long)]
        check: bool,
    },
    /// Browser smoke tests: idempotent browser install (flake-guard retry), then the
    /// `sapp-e2e` specs on chromium and webkit. Set `SAPP_BROWSER` to run one engine.
    /// The real browser run is the certification boundary -- run `just test --e2e`
    /// manually to certify.
    TestBrowser(TestBrowserArgs),
    /// Tailnet HTTPS management via `tailscale serve`: up, down, status.
    Tls(TlsArgs),
    /// Agent-stack management: codex-profile.
    Agent(AgentArgs),
    /// The test matrix through the captured gate (summary table + `RESULT` line,
    /// full output in the log): host tests by default, `--e2e` for browser smokes
    /// only, `--all` for both, `--verbose` to stream live.
    Test(TestArgs),
    /// Ship locally: `check` + `test --all` preflight, release rebuild of both
    /// halves, `tailscale serve` HTTPS proxy, tailnet-URL smoke.
    Ship(ShipArgs),
    /// Dev run: debug trunk build of the client, then `sapp-serve --hermetic`
    /// in the foreground (scratch state under .run/dev-state, null
    /// zellij/loom adapters). Ctrl-C stops it.
    Up(UpArgs),
    /// Regenerate the embedded terminal webfont CSS (`crates/frontend/client/maple-mono.css`):
    /// subset Maple Mono Regular (400) + Medium (500) to the console codepoint ranges,
    /// woff2-encode, and base64-embed. Needs `uv` (fetches fonttools on demand) and the Maple
    /// Mono TTFs under ~/.local/share/fonts/dotfiles. Forwarded by `just update`.
    UpdateFonts,
    /// Compile the client's Tailwind input stylesheet to `styles/generated.css`,
    /// provisioning the pinned standalone Tailwind v4 CLI on first use. Run by the
    /// Trunk `pre_build` hook (replaces the retired stylance CLI).
    Tailwind,
}

/// Flags for `test`.
#[derive(clap::Args)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "one field per command-line switch; clap owns the shape"
)]
pub struct TestArgs {
    /// Browser e2e smokes only. Conflicts with `--all`.
    #[arg(long, conflicts_with = "all")]
    pub e2e: bool,
    /// Host tests plus browser e2e smokes. Conflicts with `--e2e`.
    #[arg(long, conflicts_with = "e2e")]
    pub all: bool,
    /// Keep a screenshot for every browser spec under
    /// `.artifacts/e2e/success`, and print each engine directory that contains
    /// screenshots. Failing specs leave screenshots under
    /// `.artifacts/e2e/fail` either way. Affects the e2e scope only.
    #[arg(long)]
    pub evidences: bool,
    /// Stream full test output live; the log still captures it.
    #[arg(long)]
    pub verbose: bool,
}

/// Flags for `test-browser`.
#[derive(clap::Args)]
pub struct TestBrowserArgs {
    /// Keep a screenshot for every spec, passing or failing.
    #[arg(long)]
    pub evidences: bool,
}

/// Flags for `fix`.
#[derive(clap::Args)]
pub struct FixArgs {
    /// Extra arguments for `cargo clippy --fix`.
    #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
    pub args_extra: Vec<String>,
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
