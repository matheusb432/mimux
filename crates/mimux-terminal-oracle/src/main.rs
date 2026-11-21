//! `terminal-oracle`: captures Ghostty references and compares Mimux's renderer with them.
//!
//! Run it through `just oracle`; see `docs/agents/verification.md`.

#[cfg(target_os = "linux")]
mod linux {
    use std::{fs, num::NonZeroUsize, path::PathBuf, process::ExitCode, time::Duration};

    use anyhow::{Context as _, Result};
    use clap::{Args, Parser, Subcommand, ValueEnum};
    use mimux_terminal_oracle::{
        appearance::Appearance,
        bench::{self, Bench, BenchDisplay, BenchOptions, BenchReport, TerminalLauncher},
        display_events::DisplayEvents,
        fixture::{self, Manifest},
        ghostty::{self, GhosttyBinary},
        gnome_session::{PrivateSession, SessionEvents},
        mimux::MimuxBinary,
        report::{self, Artifacts},
        window::PrivateDisplay,
    };

    /// Where reports go unless `--report` names a file.
    const REPORT_DIRECTORY: &str = ".artifacts/benchmarks/terminal-oracle";

    #[derive(Parser)]
    #[command(
        name = "terminal-oracle",
        about = "Compare Mimux's terminal renderer with Ghostty"
    )]
    struct Arguments {
        /// Directory holding manifest.toml and the fixture streams.
        #[arg(long, default_value_os_t = fixture::default_directory())]
        fixtures: PathBuf,
        /// Directory for references, renders, diffs, and the report.
        #[arg(long, default_value = ".artifacts/terminal-oracle")]
        artifacts: PathBuf,
        #[command(subcommand)]
        command: Command,
    }

    #[derive(Subcommand)]
    enum Command {
        /// List the fixtures with their grids and expectations.
        List,
        /// Capture missing Ghostty references on the private display.
        References {
            /// Capture again even when a matching reference exists.
            #[arg(long)]
            force: bool,
            #[arg(long, default_value = "/usr/bin/ghostty")]
            ghostty: PathBuf,
            /// Fixtures to capture; all when omitted.
            fixtures: Vec<String>,
        },
        /// Render fixtures through Mimux and compare them with their references.
        Compare {
            /// Fixtures to compare; all when omitted.
            fixtures: Vec<String>,
        },
        /// Measure the terminals' throughput, startup, idle CPU, input latency, and frame time
        /// back to back on the private display, or with `--hardware` in the private GNOME Shell.
        Bench(BenchArguments),
    }

    /// Which terminals a benchmark session measures.
    #[derive(Clone, Copy, ValueEnum)]
    enum TerminalChoice {
        Ghostty,
        Mimux,
        Both,
    }

    #[derive(Args)]
    struct BenchArguments {
        #[arg(long, value_enum, default_value_t = TerminalChoice::Both)]
        terminal: TerminalChoice,
        /// Measure in the private headless GNOME Shell `just oracle bench --hardware` starts,
        /// whose windows draw on the box's GPU, rather than on the private X display.
        #[arg(long)]
        hardware: bool,
        #[arg(long, default_value = "/usr/bin/ghostty")]
        ghostty: PathBuf,
        /// The mimux-gui executable whose `dev-terminal` window is measured.
        #[arg(long, default_value = "target/release/mimux-gui")]
        mimux: PathBuf,
        /// Where the JSON report goes; by default a file under
        /// `.artifacts/benchmarks/terminal-oracle` named after the terminals and the time.
        #[arg(long)]
        report: Option<PathBuf>,
        /// Size of each generated output stream.
        #[arg(long, default_value = "32")]
        stream_mebibytes: NonZeroUsize,
        /// Fresh windows timed per stream kind.
        #[arg(long, default_value = "3")]
        throughput_runs: NonZeroUsize,
        #[arg(long, default_value = "10")]
        startup_launches: NonZeroUsize,
        #[arg(long, default_value = "10")]
        idle_seconds: NonZeroUsize,
        #[arg(long, default_value = "100")]
        latency_samples: NonZeroUsize,
        /// Length of each frame-time window.
        #[arg(long, default_value = "5")]
        frame_seconds: NonZeroUsize,
    }

    pub fn main() -> ExitCode {
        let arguments = Arguments::parse();
        match run(arguments) {
            Ok(code) => code,
            Err(error) => {
                eprintln!("terminal-oracle: {error:#}");
                ExitCode::FAILURE
            }
        }
    }

    fn run(arguments: Arguments) -> Result<ExitCode> {
        let manifest = Manifest::load(&arguments.fixtures)?;
        let artifacts = Artifacts::new(arguments.artifacts);
        match arguments.command {
            Command::List => {
                for fixture in &manifest.fixtures {
                    println!(
                        "{:<20} {:>3}x{:<3} {}",
                        fixture.name.as_str(),
                        fixture.grid.columns(),
                        fixture.grid.rows(),
                        fixture.expect
                    );
                }
                Ok(ExitCode::SUCCESS)
            }
            Command::References {
                force,
                ghostty,
                fixtures,
            } => references(&manifest, &artifacts, force, ghostty, &fixtures),
            Command::Compare { fixtures } => compare(&manifest, &artifacts, &fixtures),
            Command::Bench(arguments) => bench(&manifest, arguments),
        }
    }

    fn bench(manifest: &Manifest, arguments: BenchArguments) -> Result<ExitCode> {
        if arguments.hardware {
            let session = PrivateSession::from_environment()?;
            bench_on(&mut SessionEvents::connect(&session)?, manifest, arguments)
        } else {
            let display = PrivateDisplay::from_environment()?;
            bench_on(&mut DisplayEvents::connect(&display)?, manifest, arguments)
        }
    }

    fn bench_on<D: BenchDisplay>(
        display: &mut D,
        manifest: &Manifest,
        arguments: BenchArguments,
    ) -> Result<ExitCode> {
        let ghostty = match arguments.terminal {
            TerminalChoice::Ghostty | TerminalChoice::Both => {
                Some(GhosttyBinary::verify(arguments.ghostty)?)
            }
            TerminalChoice::Mimux => None,
        };
        let mimux = match arguments.terminal {
            TerminalChoice::Mimux | TerminalChoice::Both => {
                Some(MimuxBinary::verify(arguments.mimux)?)
            }
            TerminalChoice::Ghostty => None,
        };
        let terminals: Vec<&dyn TerminalLauncher> = [
            ghostty
                .as_ref()
                .map(|binary| binary as &dyn TerminalLauncher),
            mimux.as_ref().map(|binary| binary as &dyn TerminalLauncher),
        ]
        .into_iter()
        .flatten()
        .collect();
        let seconds = |value: NonZeroUsize| {
            u64::try_from(value.get())
                .map(Duration::from_secs)
                .context("the window is too long")
        };
        let options = BenchOptions {
            stream_bytes: arguments
                .stream_mebibytes
                .get()
                .checked_mul(1 << 20)
                .context("the stream is too large")?,
            throughput_runs: arguments.throughput_runs.get(),
            startup_launches: arguments.startup_launches.get(),
            idle_window: seconds(arguments.idle_seconds)?,
            latency_samples: arguments.latency_samples.get(),
            frame_window: seconds(arguments.frame_seconds)?,
        };
        let work = tempfile::Builder::new()
            .prefix("oracle-bench-")
            .tempdir()
            .context("creating a benchmark directory")?;
        let report = Bench {
            terminals: &terminals,
            manifest,
            work: work.path(),
        }
        .run(display, options)?;
        let path = arguments
            .report
            .unwrap_or_else(|| default_report_path(&report, arguments.hardware));
        bench::write_report(&path, &report)?;
        print!("{}", report.summary());
        println!("report in {}", path.display());
        Ok(ExitCode::SUCCESS)
    }

    /// Names the report after its terminals, its mode, and when it was measured, such as
    /// `ghostty-1.4.0-vs-mimux-0.1.0-1792739478.json` or
    /// `ghostty-1.4.0-vs-mimux-0.1.0-hardware-1792739478.json`.
    fn default_report_path(report: &BenchReport, hardware: bool) -> PathBuf {
        let terminals = report
            .terminals
            .iter()
            .map(|terminal| terminal.terminal.to_lowercase().replace(' ', "-"))
            .collect::<Vec<_>>()
            .join("-vs-");
        let mode = if hardware { "-hardware" } else { "" };
        PathBuf::from(REPORT_DIRECTORY).join(format!(
            "{terminals}{mode}-{}.json",
            report.measured_at_unix_seconds
        ))
    }

    fn references(
        manifest: &Manifest,
        artifacts: &Artifacts,
        force: bool,
        ghostty: PathBuf,
        names: &[String],
    ) -> Result<ExitCode> {
        let display = PrivateDisplay::from_environment()?;
        let binary = GhosttyBinary::verify(ghostty)?;
        let (mut captured, mut cached) = (0, 0);
        for fixture in manifest.select(names)? {
            let appearance = Appearance::for_fixture(manifest, fixture)?;
            let path = artifacts.reference(fixture, &appearance);
            if path.exists() && !force {
                println!("cached   {:<20} {}", fixture.name.as_str(), path.display());
                cached += 1;
                continue;
            }
            let work = tempfile::Builder::new()
                .prefix(&format!("oracle-{}-", fixture.name))
                .tempdir()
                .context("creating a capture directory")?;
            let image =
                ghostty::capture_fixture(&display, &binary, fixture, &appearance, work.path())
                    .with_context(|| format!("capturing fixture `{}`", fixture.name))?;
            image.write_png(&path)?;
            println!("captured {:<20} {}", fixture.name.as_str(), path.display());
            captured += 1;
        }
        remove_stale_references(manifest, artifacts)?;
        println!("{captured} captured, {cached} cached");
        Ok(ExitCode::SUCCESS)
    }

    /// Deletes references no current fixture configuration names.
    fn remove_stale_references(manifest: &Manifest, artifacts: &Artifacts) -> Result<()> {
        let mut current = Vec::new();
        for fixture in &manifest.fixtures {
            current
                .push(artifacts.reference(fixture, &Appearance::for_fixture(manifest, fixture)?));
        }
        let Some(directory) = current.first().and_then(|path| path.parent()) else {
            return Ok(());
        };
        for entry in fs::read_dir(directory)? {
            let path = entry?.path();
            if path.extension().is_some_and(|extension| extension == "png")
                && !current.contains(&path)
            {
                fs::remove_file(&path)?;
            }
        }
        Ok(())
    }

    fn compare(manifest: &Manifest, artifacts: &Artifacts, names: &[String]) -> Result<ExitCode> {
        let fixtures = manifest.select(names)?;
        let mut results = Vec::with_capacity(fixtures.len());
        let mut appearances = Vec::with_capacity(fixtures.len());
        for fixture in &fixtures {
            appearances.push(Appearance::for_fixture(manifest, fixture)?);
        }
        for (fixture, appearance) in fixtures.iter().zip(&appearances) {
            let outcome = report::compare_fixture(artifacts, fixture, appearance)
                .with_context(|| format!("comparing fixture `{}`", fixture.name))?;
            println!("{:<20} {outcome}", fixture.name.as_str());
            results.push((*fixture, appearance, outcome));
        }
        let passed = results
            .iter()
            .filter(|(_, _, outcome)| outcome.passed())
            .count();
        let path = report::write_report(artifacts, &results)?;
        println!(
            "{passed} of {} fixtures pass; report in {}",
            results.len(),
            path.display()
        );
        Ok(if passed == results.len() {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        })
    }
}

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    linux::main()
}

#[cfg(not(target_os = "linux"))]
fn main() -> std::process::ExitCode {
    eprintln!("terminal-oracle runs only on Linux");
    std::process::ExitCode::FAILURE
}
