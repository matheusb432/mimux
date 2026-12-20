use clap::{Parser, Subcommand};

/// Repository automation.
#[derive(Parser)]
#[command(version, about = "repository automation")]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand)]
pub enum Command {
    /// Build and install Mimux's Android app.
    Android {
        #[command(subcommand)]
        command: AndroidCommand,
    },
    /// Build the frontend before the backend server that embeds it.
    Build(BuildArgs),
    /// Build the client, preserving unchanged embedded assets.
    BuildClient {
        /// Native Trunk build arguments after `--`.
        #[arg(last = true)]
        arguments: Vec<String>,
    },
    /// Fail with the fix when this checkout lacks what `just setup` prepares.
    #[command(hide = true)]
    CheckSetup,
    /// Enforce workspace crate roles and dependency direction.
    CheckStructure,
    /// Check the shared library package set natively and for wasm.
    #[command(hide = true)]
    CheckSharedLibraries,
    /// Refresh or check the committed SQLite schema snapshot.
    Schema {
        /// Verify schema drift without rewriting the snapshot.
        #[arg(long)]
        check: bool,
    },
    /// Create and migrate the disposable database used by online SQL compilation.
    DatabaseSetup,
    /// Run the release gate, rebuild, and deploy the loopback server.
    Ship(ShipArgs),
    /// Run the hot-reloading hermetic development server.
    Up(UpArgs),
    /// Download the pinned Maple Mono release and regenerate the browser fonts.
    UpdateFonts,
    /// Generate the notices shipped with each release artifact.
    Licenses { target: String },
    /// Package release binaries and notices for one platform.
    Package {
        target: crate::verbs::package::Target,
        #[arg(long)]
        desktop: bool,
    },
    /// Compile the client SCSS stylesheet with the native Rust compiler.
    Styles,
    /// Rasterize the hand-authored SVG icon into its committed PWA PNGs.
    Icons,
}

#[derive(Subcommand)]
pub enum AndroidCommand {
    /// Publish the app and update attached USB phones whose sources changed.
    Update,
    /// Write the computer list onto a device from this box's Mimux configuration.
    Computers {
        /// The device's adb serial.
        serial: String,
    },
    /// Print the fingerprint of the sources an Android build compiles.
    SourceFingerprint,
    /// Reserve a new build number, also considering the app on a target device.
    VersionCode { serial: Option<String> },
}

#[derive(clap::Args)]
pub struct BuildArgs {
    /// Build both halves with release optimizations.
    #[arg(long)]
    pub release: bool,
}

#[derive(clap::Args)]
pub struct ShipArgs {
    /// Skip the check and test preflight.
    #[arg(short = 'f', long)]
    pub force: bool,
}

#[derive(clap::Args)]
pub struct UpArgs {
    /// Build and run both halves in release mode.
    #[arg(short = 'r', long)]
    pub release: bool,
}
