use std::{
    collections::BTreeMap,
    fs::File,
    io::Write as _,
    sync::{Mutex, OnceLock},
};

const OUTPUT_ENVIRONMENT_VARIABLE: &str = "GTL_STAGE_TRACE_FILE";

static OUTPUT: OnceLock<Option<File>> = OnceLock::new();
static TIMER_TOTALS_NS: Mutex<BTreeMap<&'static str, u64>> = Mutex::new(BTreeMap::new());

/// `CLOCK_MONOTONIC`, which the benchmark runner reads too, so marks from several processes share
/// one timeline with its observations.
#[must_use]
pub fn now_ns() -> u64 {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `time` is a valid, exclusively borrowed timespec for the call.
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &raw mut time) };
    u64::try_from(time.tv_sec).unwrap_or_default() * 1_000_000_000
        + u64::try_from(time.tv_nsec).unwrap_or_default()
}

fn output() -> Option<&'static File> {
    OUTPUT
        .get_or_init(|| {
            let path = std::env::var_os(OUTPUT_ENVIRONMENT_VARIABLE)?;
            File::options().create(true).append(true).open(path).ok()
        })
        .as_ref()
}

/// Each line is one append, so concurrent processes can share the output file.
pub fn mark(name: &str, detail: &str) {
    let time_ns = now_ns();
    if let Some(mut output) = output() {
        let line = format!("{time_ns} {} {name} {detail}\n", std::process::id());
        let _ = output.write_all(line.as_bytes());
    }
}

pub fn add_time(name: &'static str, started_ns: u64) {
    let elapsed_ns = now_ns().saturating_sub(started_ns);
    if let Ok(mut totals) = TIMER_TOTALS_NS.lock() {
        *totals.entry(name).or_default() += elapsed_ns;
    }
}

pub fn flush_timers() {
    if let Ok(mut totals) = TIMER_TOTALS_NS.lock() {
        for (name, total_ns) in std::mem::take(&mut *totals) {
            mark(name, &total_ns.to_string());
        }
    }
}
