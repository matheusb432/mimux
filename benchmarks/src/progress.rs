//! Live progress for benchmark reports that measure several launches.
//!
//! An interactive stderr shows an animated bar with the current step and phase, the elapsed time,
//! and a remaining-time estimate once the first step finishes. Other outputs, including CI, get one
//! stderr line per step and phase.

use std::{
    fmt::Display,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use anyhow::{Context as _, Result};
use indicatif::{FormattedDuration, ProgressBar, ProgressDrawTarget, ProgressState, ProgressStyle};

use crate::statistics::duration_ns;

const TICK_INTERVAL: Duration = Duration::from_millis(200);
const STARTING_TEMPLATE: &str = "{spinner:.cyan} {prefix:.cyan.bold} [{bar:24.#F28500/#F28500}] {pos}/{len} {elapsed_precise} {wide_msg}";
const ESTIMATING_TEMPLATE: &str = "{spinner:.cyan} {prefix:.cyan.bold} [{bar:24.#F28500/#F28500}] {pos}/{len} {elapsed_precise} (eta {remaining}) {wide_msg}";

/// Progress across a report's measured steps.
///
/// Dropping it clears the bar, so errors print on a clean line.
pub struct Progress {
    bar: ProgressBar,
    presentation: Presentation,
    estimating_style: ProgressStyle,
    completed_elapsed_nanos: Arc<AtomicU64>,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Presentation {
    /// An animated bar redrawn on an interactive stderr.
    Bar,
    /// One stderr line per step and phase for logs and CI.
    Lines,
}

impl Progress {
    /// Starts progress over `step_count` measured steps.
    ///
    /// # Errors
    ///
    /// Returns an error when `step_count` exceeds `u64` or a progress template is invalid.
    pub fn start(step_count: usize) -> Result<Self> {
        let step_count = u64::try_from(step_count).context("benchmark step count exceeds u64")?;
        let bar = ProgressBar::with_draw_target(Some(step_count), ProgressDrawTarget::stderr());
        let presentation = if bar.is_hidden() || std::env::var_os("CI").is_some() {
            Presentation::Lines
        } else {
            Presentation::Bar
        };
        let completed_elapsed_nanos = Arc::new(AtomicU64::new(0));
        let estimate_source = Arc::clone(&completed_elapsed_nanos);
        let estimating_style = style(ESTIMATING_TEMPLATE)?.with_key(
            "remaining",
            move |state: &ProgressState, writer: &mut dyn std::fmt::Write| {
                let remaining = remaining_duration(
                    state.elapsed(),
                    Duration::from_nanos(estimate_source.load(Ordering::Relaxed)),
                    state.pos(),
                    state.len().unwrap_or_default(),
                );
                let _ = write!(writer, "{}", FormattedDuration(remaining));
            },
        );
        match presentation {
            Presentation::Bar => {
                bar.set_style(style(STARTING_TEMPLATE)?);
                bar.set_prefix("Measuring");
                bar.enable_steady_tick(TICK_INTERVAL);
            }
            Presentation::Lines => bar.set_draw_target(ProgressDrawTarget::hidden()),
        }
        Ok(Self {
            bar,
            presentation,
            estimating_style,
            completed_elapsed_nanos,
        })
    }

    /// Begins the next measured step, such as one launch of one workload.
    pub fn step(&self, label: impl Into<String>) -> Step<'_> {
        let label = label.into();
        match self.presentation {
            Presentation::Bar => self.bar.set_message(label.clone()),
            Presentation::Lines => eprintln!("{} {label}", self.position()),
        }
        Step {
            progress: self,
            label,
            phase: String::new(),
        }
    }

    /// Prints a result line to stdout above the bar.
    pub fn println(&self, line: impl Display) {
        self.bar.suspend(|| println!("{line}"));
    }

    /// Clears the bar before the report prints its summary.
    pub fn finish(self) {
        self.bar.finish_and_clear();
    }

    fn position(&self) -> String {
        format!(
            "[{}/{}]",
            self.bar.position().saturating_add(1),
            self.bar.length().unwrap_or_default()
        )
    }
}

impl Drop for Progress {
    fn drop(&mut self) {
        self.bar.finish_and_clear();
    }
}

/// One measured step whose phase stays visible until it finishes.
pub struct Step<'progress> {
    progress: &'progress Progress,
    label: String,
    phase: String,
}

impl Step<'_> {
    /// Shows the step's current phase, such as starting the server.
    ///
    /// Call it outside measured windows; line output writes to stderr immediately.
    pub fn phase(&mut self, phase: impl Into<String>) {
        self.phase = phase.into();
        match self.progress.presentation {
            Presentation::Bar => self
                .progress
                .bar
                .set_message(format!("{}: {}", self.label, self.phase)),
            Presentation::Lines => eprintln!(
                "{} {}: {}",
                self.progress.position(),
                self.label,
                self.phase
            ),
        }
    }

    /// Shows how much of the current phase is done; line output omits these updates.
    pub fn count(&self, completed: impl Display, total: impl Display) {
        if self.progress.presentation == Presentation::Bar {
            self.progress.bar.set_message(format!(
                "{}: {} {completed}/{total}",
                self.label, self.phase
            ));
        }
    }

    /// Prints a diagnostic line to stderr above the bar.
    pub fn eprintln(&self, line: impl Display) {
        self.progress.bar.suspend(|| eprintln!("{line}"));
    }

    /// Prints the step's result line and advances the bar.
    pub fn finish(self, result: impl Display) {
        self.progress.println(result);
        self.progress
            .completed_elapsed_nanos
            .store(duration_ns(self.progress.bar.elapsed()), Ordering::Relaxed);
        self.progress.bar.inc(1);
        if self.progress.bar.position() == 1 {
            self.progress
                .bar
                .set_style(self.progress.estimating_style.clone());
        }
    }
}

fn style(template: &str) -> Result<ProgressStyle> {
    Ok(ProgressStyle::with_template(template)
        .context("parsing a benchmark progress template")?
        .progress_chars("=> "))
}

/// Projects the mean completed step over the remaining steps, counting down through the current
/// one.
///
/// indicatif's `{eta}` decays its rate on every steady tick, so steps lasting tens of seconds
/// report hours.
fn remaining_duration(
    elapsed: Duration,
    completed_elapsed: Duration,
    completed: u64,
    total: u64,
) -> Duration {
    if completed == 0 {
        return Duration::ZERO;
    }
    let projected_nanos = completed_elapsed
        .as_nanos()
        .saturating_mul(u128::from(total.saturating_sub(completed)))
        / u128::from(completed);
    let current_step_nanos = elapsed.saturating_sub(completed_elapsed).as_nanos();
    let remaining_nanos = projected_nanos.saturating_sub(current_step_nanos);
    Duration::from_nanos(u64::try_from(remaining_nanos).unwrap_or(u64::MAX))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{ESTIMATING_TEMPLATE, STARTING_TEMPLATE, remaining_duration, style};

    #[test]
    fn progress_templates_parse() {
        style(STARTING_TEMPLATE).unwrap();
        style(ESTIMATING_TEMPLATE).unwrap();
    }

    #[test]
    fn remaining_time_counts_down_through_the_current_step() {
        let completed_elapsed = Duration::from_secs(400);

        assert_eq!(
            remaining_duration(Duration::from_secs(410), completed_elapsed, 10, 12),
            Duration::from_secs(70)
        );
        assert_eq!(
            remaining_duration(Duration::from_secs(500), completed_elapsed, 10, 12),
            Duration::ZERO
        );
        assert_eq!(
            remaining_duration(Duration::from_secs(30), Duration::ZERO, 0, 12),
            Duration::ZERO
        );
    }
}
