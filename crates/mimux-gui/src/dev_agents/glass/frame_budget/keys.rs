//! The typing probe of [the frame budget scene](super): while the scene records, it presses and
//! releases a printable key through the private GNOME Shell's harness about every interval, and
//! hears the program's terminal take each key's bytes and give the read after them, which
//! [the input latency report](super::input_latency) follows to the screen. The loads' programs
//! leave the terminal's echo on, so its line discipline echoes each key.

use std::{
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use anyhow::Context as _;
use gtk4::{gio, glib, prelude::*};
use mimux_gui::tab_terminal::{OutputSequence, ProgramTerminalProbe};

use super::input_latency::{EchoRead, InputWrite};

const HARNESS_BUS_NAME: &str = "org.gnome.Shell";
const HARNESS_PATH: &str = "/io/github/mimux/Session";
const HARNESS_INTERFACE: &str = "io.github.mimux.Session1";
const HARNESS_CALL_TIMEOUT_MS: i32 = 1_000;
/// The keys typed in turn, `a` to `z`, whose X keysyms are their ASCII codes.
const KEYVALS: std::ops::RangeInclusive<u32> = 0x61..=0x7A;
/// Bounds the records a run keeps.
const WRITES_MAX: usize = 100_000;

/// What the program's terminal did with typed keys while the probe recorded.
#[derive(Debug, Default)]
pub(super) struct TerminalRecords {
    pub(super) writes: Vec<InputWrite>,
    pub(super) echoes: Vec<EchoRead>,
}

/// Hears the program's terminal take key bytes and give the read after them.
#[derive(Debug, Default)]
pub(super) struct TerminalTrace {
    recording: AtomicBool,
    /// Whether key bytes went in since the last read, so the next read is their echo.
    awaiting_echo: AtomicBool,
    records: Mutex<TerminalRecords>,
}

impl TerminalTrace {
    pub(super) fn set_recording(&self, recording: bool) {
        self.recording.store(recording, Ordering::Release);
    }

    pub(super) fn take(&self) -> TerminalRecords {
        std::mem::take(&mut *self.lock())
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, TerminalRecords> {
        self.records.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl ProgramTerminalProbe for TerminalTrace {
    fn input_written(&self, output_sequence: OutputSequence) {
        if !self.recording.load(Ordering::Acquire) {
            return;
        }
        let handled_us = monotonic_us();
        let mut records = self.lock();
        if records.writes.len() < WRITES_MAX {
            records.writes.push(InputWrite {
                handled_us,
                output_sequence,
            });
        }
        self.awaiting_echo.store(true, Ordering::Release);
    }

    fn output_read(&self, output_sequence: OutputSequence) {
        // A load first, so the reads of a flood without typing write nothing shared.
        if !self.awaiting_echo.load(Ordering::Acquire)
            || !self.awaiting_echo.swap(false, Ordering::AcqRel)
        {
            return;
        }
        let echo_us = monotonic_us();
        let mut records = self.lock();
        if records.echoes.len() < WRITES_MAX {
            records.echoes.push(EchoRead {
                echo_us,
                output_sequence,
            });
        }
    }
}

/// `GLib`'s monotonic clock, `CLOCK_MONOTONIC`, in microseconds.
pub(super) fn monotonic_us() -> u64 {
    u64::try_from(glib::monotonic_time()).unwrap_or(0)
}

/// The keys typed, by when the harness pressed each, and why typing stopped early, when it did.
#[derive(Debug, Default)]
pub(super) struct Typed {
    pub(super) pressed_us: Vec<u64>,
    pub(super) problem: Option<String>,
}

/// Presses and releases a key about every `interval`, a quarter of it earlier or later at
/// random, for `duration`; a harness call that fails stops the typing.
pub(super) async fn type_keys(interval: Duration, duration: Duration) -> Typed {
    let mut typed = Typed::default();
    let connection = match gio::bus_get_future(gio::BusType::Session).await {
        Ok(connection) => connection,
        Err(error) => {
            typed.problem = Some(format!("reaching the session bus failed: {error}"));
            return typed;
        }
    };
    let deadline = glib::monotonic_time()
        .saturating_add(i64::try_from(duration.as_micros()).unwrap_or(i64::MAX));
    let mut jitter = Jitter::new(monotonic_us());
    for keyval in KEYVALS.cycle() {
        glib::timeout_future(jitter.around(interval)).await;
        if glib::monotonic_time() >= deadline {
            break;
        }
        match press_and_release(&connection, keyval).await {
            Ok(pressed_us) => typed.pressed_us.push(pressed_us),
            Err(error) => {
                typed.problem = Some(format!("{error:#}"));
                break;
            }
        }
    }
    typed
}

/// Presses `keyval` and releases it; returns when the harness pressed it.
async fn press_and_release(connection: &gio::DBusConnection, keyval: u32) -> anyhow::Result<u64> {
    let call = |method: &'static str, reply: &'static str| {
        connection.call_future(
            Some(HARNESS_BUS_NAME),
            HARNESS_PATH,
            HARNESS_INTERFACE,
            method,
            Some(&(keyval,).to_variant()),
            glib::VariantTy::new(reply).ok(),
            gio::DBusCallFlags::NONE,
            HARNESS_CALL_TIMEOUT_MS,
        )
    };
    let pressed = call("PressKey", "(t)")
        .await
        .context("pressing a key through the harness; is this the private GNOME Shell?")?;
    let (pressed_us,) = pressed
        .get::<(u64,)>()
        .context("the harness's PressKey answered another type")?;
    call("ReleaseKey", "()")
        .await
        .context("releasing a key through the harness")?;
    Ok(pressed_us)
}

/// Spreads the keys' intervals by up to a quarter of the interval either way, from a xorshift
/// generator, so they do not lock to the refresh.
struct Jitter(u64);

impl Jitter {
    fn new(seed: u64) -> Self {
        Self(seed | 1)
    }

    fn around(&mut self, interval: Duration) -> Duration {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        let interval_us = u64::try_from(interval.as_micros()).unwrap_or(u64::MAX);
        let spread_us = interval_us / 4;
        let offset_us = self.0 % (2 * spread_us + 1);
        Duration::from_micros((interval_us - spread_us).saturating_add(offset_us))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intervals_stay_within_a_quarter_of_the_interval() {
        let mut jitter = Jitter::new(12_345);
        let interval = Duration::from_millis(100);
        let intervals: Vec<Duration> = (0..1_000).map(|_| jitter.around(interval)).collect();
        assert!(intervals.iter().all(|interval| {
            (Duration::from_millis(75)..=Duration::from_millis(125)).contains(interval)
        }));
        assert!(
            intervals
                .iter()
                .any(|interval| *interval < Duration::from_millis(90))
        );
        assert!(
            intervals
                .iter()
                .any(|interval| *interval > Duration::from_millis(110))
        );
    }
}
