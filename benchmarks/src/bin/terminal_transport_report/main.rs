//! Release-mode raw-versus-Protobuf terminal WebSocket comparison.

mod allocator;
mod model;
mod orchestrator;
mod worker;

use anyhow::{Result, bail};

#[global_allocator]
static GLOBAL_ALLOCATOR: allocator::CountingAllocator = allocator::CountingAllocator;

fn main() {
    if let Err(error) = run() {
        eprintln!("terminal transport benchmark failed: {error:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    if let Some(request) = worker::WorkerRequest::from_environment()? {
        let sample = worker::execute(request)?;
        serde_json::to_writer(std::io::stdout(), &sample)?;
        return Ok(());
    }

    let arguments = std::env::args().skip(1).collect::<Vec<_>>();
    let update = match arguments.as_slice() {
        [] => false,
        [argument] if argument == "--update" => true,
        _ => bail!("usage: just bench-transport [--update]"),
    };
    orchestrator::run(update)
}
