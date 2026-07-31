use std::path::PathBuf;

use anyhow::Result;
use clap::Parser;

mod cli;
mod env;
mod process;
mod sqlx_cli;
mod tailscale;
mod task;
mod verbs;

fn main() {
    if let Err(e) = run(cli::Cli::parse()) {
        eprintln!("Error: {e:#}");
        std::process::exit(1);
    }
}

fn run(cli: cli::Cli) -> Result<()> {
    let root = repo_root();
    match cli.command {
        cli::Command::Build(args) => verbs::build::exec(&root, args.release),
        cli::Command::Fmt => verbs::format::run(&root),
        cli::Command::FmtCheck => verbs::format::check(&root),
        cli::Command::Lint => verbs::lint::run(&root),
        cli::Command::Fix(args) => verbs::fix::run(&root, &args.args_extra),
        cli::Command::Check => verbs::check::exec(&root),
        cli::Command::CheckStructure => verbs::check_structure::exec(&root),
        cli::Command::Prepare { check } => verbs::prepare::exec(&root, check),
        cli::Command::TestBrowser(args) => verbs::browser::exec(&root, args.evidences),
        cli::Command::Tls(args) => verbs::tls::dispatch(&args, &root),
        cli::Command::Test(args) => verbs::test::exec(&root, &args),
        cli::Command::Ship(args) => verbs::ship::exec(&root, &args),
        cli::Command::Up(args) => verbs::up::exec(&root, &args),
        cli::Command::UpdateFonts => verbs::fonts::exec(&root),
        cli::Command::Tailwind => verbs::tailwind::exec(&root),
        cli::Command::Icons => verbs::icons::exec(&root),
    }
}

fn repo_root() -> PathBuf {
    if let Ok(override_path) = std::env::var("XTASK_ROOT_OVERRIDE") {
        return PathBuf::from(override_path);
    }
    let current_directory =
        std::env::current_dir().expect("resolving the current directory failed");
    current_directory
        .ancestors()
        .find(|directory| {
            directory.join("Cargo.toml").is_file() && directory.join("xtask").is_dir()
        })
        .expect("resolving the workspace root failed")
        .to_path_buf()
}
