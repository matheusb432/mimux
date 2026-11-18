use std::path::PathBuf;

use clap::{Parser, Subcommand};
use pwf_cli::{
    command::{DOCTOR_COMMAND, SERVER_BINARY_COMMAND, SERVER_DOCTOR_COMMAND},
    console::Console,
    doctor,
};

/// Run the local pwf background server in the foreground.
#[derive(Parser)]
#[command(name = SERVER_BINARY_COMMAND.name(), version)]
struct Arguments {
    #[arg(long, hide = true)]
    managed: bool,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Check startup prerequisites without starting the server or changing its database.
    #[command(name = SERVER_DOCTOR_COMMAND.name())]
    Doctor(doctor::Arguments),
    #[command(
        hide = true,
        about = "Internal one-shot snapshot operations for `pwf data export` and `pwf data import`."
    )]
    Data {
        #[command(subcommand)]
        command: DataCommand,
    },
}

#[derive(Subcommand)]
enum DataCommand {
    #[command(
        about = "Writes a snapshot of the live database and user settings into a new directory."
    )]
    Export {
        #[arg(long)]
        to: PathBuf,
    },
    #[command(about = "Stages and validates the snapshot database and user settings.")]
    StageImport {
        #[arg(long)]
        from: PathBuf,
    },
    #[command(
        about = "Publishes the staged database and settings with rollback recovery. The server must already be stopped."
    )]
    FinishImport {
        #[arg(long)]
        from: PathBuf,
    },
}

/// Serves the concurrent agents and frontends of one user; scaling with cores only multiplies
/// per-thread allocator caches.
const WORKER_THREAD_COUNT: usize = 6;
/// Blocking work never waits on other blocking work, so excess operations queue instead of
/// deadlocking.
const BLOCKING_THREAD_COUNT_MAX: usize = 8;
/// glibc keeps freed memory in each thread's arena, so the resident server periodically returns
/// free pages to the OS.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
const HEAP_TRIM_INTERVAL: std::time::Duration = std::time::Duration::from_secs(30);

fn main() -> anyhow::Result<()> {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(WORKER_THREAD_COUNT)
        .max_blocking_threads(BLOCKING_THREAD_COUNT_MAX)
        .enable_all()
        .build()?
        .block_on(run())
}

async fn run() -> anyhow::Result<()> {
    let arguments = Arguments::parse();
    match arguments.command {
        Some(Command::Doctor(doctor_arguments)) => {
            let report = pwf_server::doctor::inspect().await;
            println!(
                "{}",
                doctor_arguments.render(&report, Console::from_terminal())?
            );
            if report.failed() {
                std::process::exit(1);
            }
            Ok(())
        }
        Some(Command::Data { command }) => {
            if let Err(error) = run_data_command(command).await {
                eprintln!("Error: {error:#}");
                std::process::exit(1);
            }
            Ok(())
        }
        None => {
            #[cfg(all(target_os = "linux", target_env = "gnu"))]
            tokio::spawn(trim_heap_periodically());
            run_server(arguments.managed).await
        }
    }
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
async fn trim_heap_periodically() {
    let mut interval = tokio::time::interval(HEAP_TRIM_INTERVAL);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        interval.tick().await;
        // SAFETY: `malloc_trim` only releases free heap pages and synchronizes with allocation.
        let _ = tokio::task::spawn_blocking(|| unsafe { libc::malloc_trim(0) }).await;
    }
}

async fn run_server(managed: bool) -> anyhow::Result<()> {
    match pwf_server::run().await {
        Ok(()) => Ok(()),
        Err(pwf_server::RunError::MigrationHistory(reason)) => {
            eprintln!(
                "Error: {reason}\nRun `{DOCTOR_COMMAND}` for migration compatibility and recovery actions."
            );
            // launchd and Task Scheduler retry nonzero exits without a per-code exception.
            let code = if managed && !cfg!(target_os = "linux") {
                0
            } else {
                78
            };
            std::process::exit(code);
        }
        Err(pwf_server::RunError::Runtime(error)) => Err(error),
    }
}

async fn run_data_command(command: DataCommand) -> anyhow::Result<()> {
    match command {
        DataCommand::Export { to } => {
            let schema_version = pwf_server::data::export(&to).await?;
            eprintln!(
                "exported pwf data at schema version {schema_version} to {}",
                to.display()
            );
        }
        DataCommand::StageImport { from } => {
            let staged = pwf_server::data::stage_import(&from).await?;
            eprintln!(
                "staged pwf data from {} and migrated schema version {} to {}",
                from.display(),
                staged.snapshot_schema_version,
                staged.schema_version
            );
        }
        DataCommand::FinishImport { from } => {
            pwf_server::data::finish_import(&from).await?;
        }
    }
    Ok(())
}
