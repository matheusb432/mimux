use anyhow::{Result, bail};
use clap::Args;
use mimux_benchmarks::{Benchmark, BenchmarkCase, PACKAGE_NAME};

use crate::{task, task::Step};

const FAST_SAMPLE_SIZE: usize = 100;
const FAST_WARM_UP_SECONDS: u64 = 5;
const FAST_MEASUREMENT_SECONDS: u64 = 5;
const MINIMUM_SAMPLE_SIZE: usize = 10;

#[derive(Args, Debug)]
pub(crate) struct BenchArguments {
    /// Criterion target to run.
    #[arg(long, value_enum, default_value_t = Benchmark::Bridge)]
    benchmark: Benchmark,
    /// Run the selected target's bounded Criterion preset.
    #[arg(
        long,
        conflicts_with_all = ["case", "sample_size", "criterion_arguments"]
    )]
    fast: bool,
    /// Run exactly one case owned by the selected target.
    #[arg(long, value_enum, conflicts_with = "fast")]
    case: Option<BenchmarkCase>,
    /// Override the Criterion sample count.
    #[arg(long, value_parser = parse_sample_size, conflicts_with = "fast")]
    sample_size: Option<usize>,
    /// Additional arguments forwarded to Criterion after `--`.
    #[arg(last = true, allow_hyphen_values = true, conflicts_with = "fast")]
    criterion_arguments: Vec<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum BenchmarkSelection {
    Standard {
        case: Option<BenchmarkCase>,
        sample_size: Option<usize>,
    },
    Fast,
}

impl BenchArguments {
    fn selection(&self) -> BenchmarkSelection {
        if self.fast {
            BenchmarkSelection::Fast
        } else {
            BenchmarkSelection::Standard {
                case: self.case,
                sample_size: self.sample_size,
            }
        }
    }
}

fn parse_sample_size(value: &str) -> Result<usize, String> {
    let sample_size = value
        .parse::<usize>()
        .map_err(|_| "sample size must be a positive integer".to_owned())?;
    if sample_size < MINIMUM_SAMPLE_SIZE {
        return Err(format!(
            "sample size must be at least {MINIMUM_SAMPLE_SIZE}"
        ));
    }
    Ok(sample_size)
}

pub(crate) fn run(arguments: &BenchArguments, root: &std::path::Path) -> Result<()> {
    let step = benchmark_step(
        arguments.benchmark,
        arguments.selection(),
        &arguments.criterion_arguments,
    )?;
    task::run(&step, root)
}

fn append_standard_arguments(
    arguments: &mut Vec<String>,
    benchmark: Benchmark,
    case: Option<BenchmarkCase>,
    sample_size: Option<usize>,
    criterion_arguments: &[String],
) -> Result<()> {
    if let Some(case) = case {
        if case.benchmark() != benchmark {
            bail!("benchmark case {case} belongs to {}", case.benchmark());
        }
        arguments.extend([case.to_string(), "--exact".to_owned()]);
    }
    if let Some(sample_size) = sample_size {
        arguments.extend(["--sample-size".to_owned(), sample_size.to_string()]);
    }
    arguments.extend(criterion_arguments.iter().cloned());
    Ok(())
}

fn benchmark_step(
    benchmark: Benchmark,
    selection: BenchmarkSelection,
    criterion_arguments: &[String],
) -> Result<Step> {
    let Some(cargo_target) = benchmark.cargo_target() else {
        bail!("benchmark {benchmark} is browser-owned; run `just bench-browser`");
    };
    let mut arguments = vec!["bench".to_owned()];
    if matches!(selection, BenchmarkSelection::Fast) {
        arguments.push("--quiet".to_owned());
    }
    arguments.extend(
        ["-p", PACKAGE_NAME, "--bench", cargo_target, "--"]
            .into_iter()
            .map(str::to_owned),
    );

    match selection {
        BenchmarkSelection::Standard { case, sample_size } => {
            append_standard_arguments(
                &mut arguments,
                benchmark,
                case,
                sample_size,
                criterion_arguments,
            )?;
        }
        BenchmarkSelection::Fast => {
            let fast_cases = benchmark.fast_cases();
            arguments.extend([
                exact_case_filter(fast_cases),
                "--sample-size".to_owned(),
                FAST_SAMPLE_SIZE.to_string(),
                "--warm-up-time".to_owned(),
                FAST_WARM_UP_SECONDS.to_string(),
                "--measurement-time".to_owned(),
                FAST_MEASUREMENT_SECONDS.to_string(),
                "--discard-baseline".to_owned(),
                "--noplot".to_owned(),
                "--output-format".to_owned(),
                "bencher".to_owned(),
                "--color".to_owned(),
                "never".to_owned(),
            ]);
        }
    }

    Ok(Step::new("benchmark", "cargo", arguments))
}

fn exact_case_filter(cases: &[BenchmarkCase]) -> String {
    let case_names = cases
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("|");
    format!("^({case_names})$")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argument_strings(step: &Step) -> Vec<&str> {
        step.args.iter().map(String::as_str).collect()
    }

    #[test]
    fn benchmark_step_forwards_selected_case_and_sample_size() {
        let step = benchmark_step(
            Benchmark::Bridge,
            BenchmarkSelection::Standard {
                case: Some(BenchmarkCase::BridgePtyOutput4k),
                sample_size: Some(20),
            },
            &["--save-baseline".to_owned(), "candidate".to_owned()],
        )
        .unwrap();

        assert_eq!(
            argument_strings(&step),
            [
                "bench",
                "-p",
                "mimux-benchmarks",
                "--bench",
                "terminal_bridge",
                "--",
                "pty-output/4k",
                "--exact",
                "--sample-size",
                "20",
                "--save-baseline",
                "candidate"
            ]
        );
    }

    #[test]
    fn benchmark_step_uses_catalogue_fast_cases() {
        let step = benchmark_step(Benchmark::Bridge, BenchmarkSelection::Fast, &[]).unwrap();

        assert_eq!(
            argument_strings(&step),
            [
                "bench",
                "--quiet",
                "-p",
                "mimux-benchmarks",
                "--bench",
                "terminal_bridge",
                "--",
                "^(pty-output/4k)$",
                "--sample-size",
                "100",
                "--warm-up-time",
                "5",
                "--measurement-time",
                "5",
                "--discard-baseline",
                "--noplot",
                "--output-format",
                "bencher",
                "--color",
                "never"
            ]
        );
    }

    #[test]
    fn benchmark_step_rejects_a_case_from_another_target() {
        let result = benchmark_step(
            Benchmark::Bridge,
            BenchmarkSelection::Standard {
                case: Some(BenchmarkCase::WireHeartbeat),
                sample_size: None,
            },
            &[],
        );
        let error = result.err().unwrap();

        assert_eq!(
            error.to_string(),
            "benchmark case heartbeat belongs to terminal-wire"
        );
    }
}
