use std::{
    collections::VecDeque,
    io::IsTerminal,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
        mpsc::{self, RecvTimeoutError, Sender},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

use indicatif::{ProgressBar, ProgressDrawTarget, ProgressStyle};

const HISTORY_LIMIT: usize = 5;
const TICK_INTERVAL: Duration = Duration::from_millis(250);

pub(super) struct RunProgress {
    active: Option<ActiveProgress>,
    completed: Arc<AtomicUsize>,
    history: History,
    history_path: PathBuf,
    started: Instant,
}

struct ActiveProgress {
    bar: ProgressBar,
    stop: Sender<()>,
    ticker: Option<JoinHandle<()>>,
}

pub(super) struct JobProgress {
    completed: Arc<AtomicUsize>,
}

impl Drop for JobProgress {
    fn drop(&mut self) {
        self.completed.fetch_add(1, Ordering::Relaxed);
    }
}

impl RunProgress {
    pub(super) fn start(scope: &str, total: usize, verbose: bool, root: &Path) -> Self {
        let history_path = history_path(scope, root);
        let history = History::load(&history_path);
        let completed = Arc::new(AtomicUsize::new(0));
        let interactive = std::io::stderr().is_terminal() && !verbose;
        let active = if interactive {
            let mut active = ActiveProgress::start(
                scope.to_string(),
                total,
                history.estimate(),
                Arc::clone(&completed),
            );
            if active.bar.is_hidden() {
                active.stop();
                eprintln!("{}", plain_start(scope, total));
                None
            } else {
                Some(active)
            }
        } else {
            eprintln!("{}", plain_start(scope, total));
            None
        };

        Self {
            active,
            completed,
            history,
            history_path,
            started: Instant::now(),
        }
    }

    pub(super) fn job(&self) -> JobProgress {
        JobProgress {
            completed: Arc::clone(&self.completed),
        }
    }

    pub(super) fn finish(mut self, passed: bool) {
        self.stop();
        if passed {
            self.history.record(self.started.elapsed());
            self.history.save(&self.history_path);
        }
    }

    fn stop(&mut self) {
        if let Some(mut active) = self.active.take() {
            active.stop();
        }
    }
}

impl Drop for RunProgress {
    fn drop(&mut self) {
        self.stop();
    }
}

impl ActiveProgress {
    fn start(
        scope: String,
        total: usize,
        estimate: Option<Duration>,
        completed: Arc<AtomicUsize>,
    ) -> Self {
        let bar;
        if let Some(duration) = estimate {
            bar = ProgressBar::with_draw_target(
                Some(duration_millis(duration)),
                ProgressDrawTarget::stderr_with_hz(4),
            );
            bar.set_style(
                ProgressStyle::with_template("{spinner:.cyan} [{bar:24.cyan/blue}] {msg}")
                    .expect("progress template is valid")
                    .progress_chars("=> "),
            );
        } else {
            bar = ProgressBar::with_draw_target(None, ProgressDrawTarget::stderr_with_hz(4));
            bar.set_style(
                ProgressStyle::with_template("{spinner:.cyan} {msg}")
                    .expect("progress template is valid"),
            );
        }

        let (stop, receiver) = mpsc::channel();
        let ticker_bar = bar.clone();
        let ticker = std::thread::spawn(move || {
            let started = Instant::now();
            loop {
                render_tick(
                    &ticker_bar,
                    &scope,
                    total,
                    completed.load(Ordering::Relaxed),
                    estimate,
                    started.elapsed(),
                );
                match receiver.recv_timeout(TICK_INTERVAL) {
                    Ok(()) | Err(RecvTimeoutError::Disconnected) => break,
                    Err(RecvTimeoutError::Timeout) => {}
                }
            }
        });

        Self {
            bar,
            stop,
            ticker: Some(ticker),
        }
    }

    fn stop(&mut self) {
        let _ = self.stop.send(());
        if let Some(ticker) = self.ticker.take() {
            let _ = ticker.join();
        }
        self.bar.finish_and_clear();
    }
}

fn render_tick(
    bar: &ProgressBar,
    scope: &str,
    total: usize,
    completed: usize,
    estimate: Option<Duration>,
    elapsed: Duration,
) {
    if let Some(estimate) = estimate {
        bar.set_position(duration_millis(elapsed).min(duration_millis(estimate)));
        let remaining = estimate.saturating_sub(elapsed);
        bar.set_message(compact_status(scope, completed, total, Some(remaining)));
    } else {
        bar.set_message(compact_status(scope, completed, total, None));
        bar.tick();
    }
}

fn duration_millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

fn suite_word(total: usize) -> &'static str {
    if total == 1 { "suite" } else { "suites" }
}

fn plain_start(scope: &str, total: usize) -> String {
    format!("running {total} {} for {scope}...", suite_word(total))
}

fn format_remaining(remaining: Duration) -> String {
    let seconds = remaining
        .as_secs()
        .saturating_add(u64::from(remaining.subsec_nanos() > 0));
    format!("{:02}:{:02}", seconds / 60, seconds % 60)
}

fn compact_status(
    scope: &str,
    completed: usize,
    total: usize,
    remaining: Option<Duration>,
) -> String {
    match remaining {
        Some(remaining) => format!(
            "{completed}/{total} {scope} ~{}",
            format_remaining(remaining)
        ),
        None => format!("{completed}/{total} {scope} estimating..."),
    }
}

fn history_path(scope: &str, root: &Path) -> PathBuf {
    let target =
        std::env::var_os("CARGO_TARGET_DIR").map_or_else(|| root.join("target"), PathBuf::from);
    target
        .join("xtask")
        .join("timings")
        .join(format!("{scope}.txt"))
}

#[derive(Default)]
struct History {
    samples: VecDeque<u64>,
}

impl History {
    fn load(path: &Path) -> Self {
        std::fs::read_to_string(path).map_or_else(|_| Self::default(), |text| Self::parse(&text))
    }

    fn parse(text: &str) -> Self {
        let mut history = Self::default();
        for millis in text.lines().filter_map(|line| line.parse().ok()) {
            history.push(millis);
        }
        history
    }

    fn estimate(&self) -> Option<Duration> {
        let mut samples = self.samples.iter().copied().collect::<Vec<_>>();
        if samples.is_empty() {
            return None;
        }
        samples.sort_unstable();
        Some(Duration::from_millis(samples[samples.len() / 2]))
    }

    fn record(&mut self, duration: Duration) {
        self.push(duration_millis(duration));
    }

    fn push(&mut self, millis: u64) {
        if self.samples.len() == HISTORY_LIMIT {
            self.samples.pop_front();
        }
        self.samples.push_back(millis);
    }

    fn save(&self, path: &Path) {
        let Some(parent) = path.parent() else {
            return;
        };
        if std::fs::create_dir_all(parent).is_err() {
            return;
        }
        let text = self
            .samples
            .iter()
            .map(u64::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        let _ = std::fs::write(path, format!("{text}\n"));
    }

    #[cfg(test)]
    fn samples(&self) -> Vec<u64> {
        self.samples.iter().copied().collect()
    }
}

#[cfg(test)]
mod tests {
    use std::{
        path::{Path, PathBuf},
        time::Duration,
    };

    use super::{History, compact_status, format_remaining, history_path, plain_start};

    #[test]
    fn history_uses_the_median_of_the_latest_five_successes() {
        let history = History::parse("1000\n7000\n3000\ninvalid\n5000\n9000\n11000\n");

        assert_eq!(history.samples(), [7000, 3000, 5000, 9000, 11000]);
        assert_eq!(history.estimate(), Some(Duration::from_secs(7)));
    }

    #[test]
    fn recording_discards_the_oldest_sample() {
        let mut history = History::default();
        for seconds in 1..=6 {
            history.record(Duration::from_secs(seconds));
        }

        assert_eq!(history.samples(), [2000, 3000, 4000, 5000, 6000]);
    }

    #[test]
    fn remaining_time_uses_minutes_and_seconds() {
        assert_eq!(format_remaining(Duration::from_secs(65)), "01:05");
    }

    #[test]
    fn interactive_status_is_compact() {
        assert_eq!(
            compact_status("all", 0, 3, Some(Duration::from_secs(8))),
            "0/3 all ~00:08"
        );
        assert_eq!(compact_status("all", 0, 3, None), "0/3 all estimating...");
    }

    #[test]
    fn non_interactive_start_is_a_single_stable_line() {
        assert_eq!(plain_start("test", 2), "running 2 suites for test...");
    }

    #[test]
    fn default_history_lives_under_the_repository_root() {
        let root = Path::new("/repo");
        assert_eq!(
            history_path("all", root),
            PathBuf::from("/repo/target/xtask/timings/all.txt")
        );
    }
}
