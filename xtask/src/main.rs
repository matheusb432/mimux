use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use clap::Parser;

mod cli;
mod process;
mod sqlx_cli;
mod task;
mod verbs;

fn main() {
    if let Err(e) = run(cli::Cli::parse()) {
        eprintln!("Error: {e:#}");
        std::process::exit(1);
    }
}

fn run(cli: cli::Cli) -> Result<()> {
    let root = repo_root()?;
    match cli.command {
        cli::Command::Android { command } => match command {
            cli::AndroidCommand::Update => verbs::android::update(&root),
            cli::AndroidCommand::Computers { serial } => {
                verbs::android::write_computers(&root, serial)
            }
            cli::AndroidCommand::VersionCode { serial } => {
                verbs::android::print_version_code(&root, serial)
            }
            cli::AndroidCommand::SourceFingerprint => {
                verbs::android::print_source_fingerprint(&root)
            }
        },
        cli::Command::Build(args) => verbs::build::exec(&root, args.release),
        cli::Command::CheckSetup => verbs::check_setup::exec(&root),
        cli::Command::CheckStructure => verbs::check_structure::exec(&root),
        cli::Command::CheckSharedLibraries => verbs::shared_libraries::exec(&root),
        cli::Command::Schema { check } => verbs::schema::exec(&root, check),
        cli::Command::DatabaseSetup => verbs::database::setup_development(&root),
        cli::Command::BuildClient { arguments } => verbs::client::build(&root, &arguments),
        cli::Command::Ship(args) => verbs::ship::exec(&root, &args),
        cli::Command::Up(args) => verbs::up::exec(&root, &args),
        cli::Command::UpdateFonts => verbs::fonts::exec(&root),
        cli::Command::Licenses { target } => verbs::licenses::exec(&root, &target),
        cli::Command::Package { target, desktop } => verbs::package::exec(&root, target, desktop),
        cli::Command::Styles => verbs::styles::exec(&root),
        cli::Command::Icons => verbs::icons::exec(&root),
    }
}

fn repo_root() -> Result<PathBuf> {
    if let Ok(override_path) = std::env::var("XTASK_ROOT_OVERRIDE") {
        return Ok(PathBuf::from(override_path));
    }
    let current_directory = std::env::current_dir().context("resolving the current directory")?;
    current_directory
        .ancestors()
        .find(|directory| {
            directory.join("Cargo.toml").is_file() && directory.join("xtask").is_dir()
        })
        .map(Path::to_path_buf)
        .context("resolving the workspace root")
}
