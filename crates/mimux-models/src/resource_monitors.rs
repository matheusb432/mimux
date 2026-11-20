//! Resource monitors: recordings the server samples from Linux `/proc` of what the multiplexer,
//! tmux or herdr-core, each session's processes, mimux itself, and the system use, and the
//! reports computed from them. `docs/agents/backend.md` owns the contract.

use std::{
    fmt::{self, Display, Formatter},
    time::Duration,
};

use thiserror::Error;

use crate::system_settings::TerminalMultiplexer;

pub mod reading;
pub mod report;
pub mod sample;
pub mod snapshot;
pub mod traffic;

pub const RESOURCE_MONITOR_DURATION_MIN: Duration = Duration::from_mins(1);
pub const RESOURCE_MONITOR_DURATION_MAX: Duration = Duration::from_hours(24);
pub const RESOURCE_MONITOR_INTERVAL_MIN: Duration = Duration::from_secs(5);
pub const RESOURCE_MONITOR_INTERVAL_MAX: Duration = Duration::from_mins(10);
/// The interval a start that names none samples at, unless its duration needs a longer one to
/// stay within [`RESOURCE_MONITOR_INTERVALS_MAX`].
pub const RESOURCE_MONITOR_INTERVAL_DEFAULT: Duration = Duration::from_secs(30);
/// How many intervals one recording may span, which bounds its file.
pub const RESOURCE_MONITOR_INTERVALS_MAX: u64 = 1440;
pub const RESOURCE_MONITORS_RUNNING_MAX: usize = 4;
/// How many ended recordings the server keeps; a start deletes the oldest beyond them.
pub const RESOURCE_MONITORS_ENDED_RETAINED_MAX: usize = 32;

/// Names a recording: 8 lowercase hexadecimal digits.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct ResourceMonitorId(String);

impl ResourceMonitorId {
    pub const LENGTH: usize = 8;

    /// The identity spelled by `bits`, such as random bits for a new recording.
    #[must_use]
    pub fn from_bits(bits: u32) -> Self {
        Self(format!("{bits:08x}"))
    }

    pub fn try_new(value: String) -> Result<Self, ResourceMonitorIdError> {
        let is_id = value.len() == Self::LENGTH
            && value
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte));
        if is_id {
            Ok(Self(value))
        } else {
            Err(ResourceMonitorIdError)
        }
    }
}

impl AsRef<str> for ResourceMonitorId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl Display for ResourceMonitorId {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
#[error("a resource monitor ID is 8 lowercase hexadecimal digits")]
pub struct ResourceMonitorIdError;

/// What a recording's starter calls it: 1 to 64 characters without quotes, control characters,
/// or bidirectional formatting characters, so text that quotes it shows it as typed.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResourceMonitorLabel(String);

impl ResourceMonitorLabel {
    pub const CHARS_MAX: usize = 64;

    pub fn try_new(value: String) -> Result<Self, ResourceMonitorLabelError> {
        let is_label = (1..=Self::CHARS_MAX).contains(&value.chars().count())
            && !value.chars().any(|character| {
                character == '"' || character.is_control() || is_bidi_control(character)
            });
        if is_label {
            Ok(Self(value))
        } else {
            Err(ResourceMonitorLabelError)
        }
    }
}

impl AsRef<str> for ResourceMonitorLabel {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl Display for ResourceMonitorLabel {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// The characters Unicode's `Bidi_Control` property names, which reorder the text around them.
const fn is_bidi_control(character: char) -> bool {
    matches!(
        character,
        '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
    )
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
#[error(
    "a resource monitor label is 1 to 64 characters without quotes, control characters, or \
     bidirectional formatting characters"
)]
pub struct ResourceMonitorLabelError;

/// How long a recording runs and how often it samples, within the monitor bounds.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ResourceMonitorSchedule {
    duration: Duration,
    interval: Duration,
}

impl ResourceMonitorSchedule {
    /// Without an `interval`, samples every [`RESOURCE_MONITOR_INTERVAL_DEFAULT`], or less often
    /// when `duration` would otherwise span more than [`RESOURCE_MONITOR_INTERVALS_MAX`].
    pub fn try_new(
        duration: Duration,
        interval: Option<Duration>,
    ) -> Result<Self, ResourceMonitorScheduleError> {
        if !(RESOURCE_MONITOR_DURATION_MIN..=RESOURCE_MONITOR_DURATION_MAX).contains(&duration) {
            return Err(ResourceMonitorScheduleError::Duration);
        }
        let interval = interval.unwrap_or_else(|| {
            Duration::from_secs(duration.as_secs().div_ceil(RESOURCE_MONITOR_INTERVALS_MAX))
                .max(RESOURCE_MONITOR_INTERVAL_DEFAULT)
        });
        if !(RESOURCE_MONITOR_INTERVAL_MIN..=RESOURCE_MONITOR_INTERVAL_MAX).contains(&interval) {
            return Err(ResourceMonitorScheduleError::Interval);
        }
        if interval > duration {
            return Err(ResourceMonitorScheduleError::IntervalExceedsDuration);
        }
        if duration.as_millis() / interval.as_millis() > u128::from(RESOURCE_MONITOR_INTERVALS_MAX)
        {
            return Err(ResourceMonitorScheduleError::TooManyIntervals);
        }
        Ok(Self { duration, interval })
    }

    #[must_use]
    pub const fn duration(self) -> Duration {
        self.duration
    }

    #[must_use]
    pub const fn interval(self) -> Duration {
        self.interval
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub enum ResourceMonitorScheduleError {
    #[error("a resource monitor runs from 1 minute to 24 hours")]
    Duration,
    #[error("a resource monitor samples every 5 seconds to 10 minutes")]
    Interval,
    #[error("a resource monitor's interval cannot exceed its duration")]
    IntervalExceedsDuration,
    #[error(
        "a resource monitor spans at most 1440 intervals; sample less often or record for less time"
    )]
    TooManyIntervals,
}

/// A wall-clock instant, in microseconds since the Unix epoch.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct MonitorTime(i64);

impl MonitorTime {
    #[must_use]
    pub const fn from_unix_micros(micros: i64) -> Self {
        Self(micros)
    }

    #[must_use]
    pub const fn unix_micros(self) -> i64 {
        self.0
    }

    #[must_use]
    pub fn saturating_add(self, duration: Duration) -> Self {
        let micros = i64::try_from(duration.as_micros()).unwrap_or(i64::MAX);
        Self(self.0.saturating_add(micros))
    }

    /// How long after `earlier` this is, or zero when it is not later.
    #[must_use]
    pub fn saturating_duration_since(self, earlier: Self) -> Duration {
        u64::try_from(self.0.saturating_sub(earlier.0))
            .map_or(Duration::ZERO, Duration::from_micros)
    }
}

/// Formats as an RFC 3339 UTC instant to the second, such as `2026-11-08T10:00:00Z`.
impl Display for MonitorTime {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        match jiff::Timestamp::from_second(self.0.div_euclid(1_000_000)) {
            Ok(timestamp) => Display::fmt(&timestamp, formatter),
            Err(_) => write!(formatter, "{}us", self.0),
        }
    }
}

/// How reports and snapshots name `multiplexer`'s server: tmux's server or herdr-core's core.
pub(crate) const fn multiplexer_server_name(multiplexer: TerminalMultiplexer) -> &'static str {
    match multiplexer {
        TerminalMultiplexer::Tmux => "tmux server",
        TerminalMultiplexer::HerdrCore => "herdr-core server",
    }
}

/// How reports and snapshots name herdr-core's holders.
pub(crate) const HERDR_CORE_HOLDERS_NAME: &str = "herdr-core holders";

/// The noun that agrees with `count`.
pub(crate) const fn plural(count: u32, one: &'static str, many: &'static str) -> &'static str {
    if count == 1 { one } else { many }
}

/// Formats a span in its largest whole units, such as `2h`, `1h30m`, or `45s`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CompactDuration(pub Duration);

impl Display for CompactDuration {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        let seconds = self.0.as_secs();
        if seconds == 0 {
            return write!(formatter, "{}ms", self.0.as_millis());
        }
        let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
        if hours > 0 {
            write!(formatter, "{hours}h")?;
        }
        if minutes > 0 {
            write!(formatter, "{minutes}m")?;
        }
        if seconds > 0 {
            write!(formatter, "{seconds}s")?;
        }
        Ok(())
    }
}

/// A share of one CPU's time in percent, so 250 is two and a half CPUs busy.
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd)]
pub struct CpuPercent(f32);

impl CpuPercent {
    pub const ZERO: Self = Self(0.0);

    pub fn try_new(percent: f32) -> Result<Self, CpuPercentError> {
        if percent.is_finite() && percent >= 0.0 {
            Ok(Self(percent))
        } else {
            Err(CpuPercentError)
        }
    }

    /// The share that `ticks` of CPU time, counted `ticks_per_second`, took of `elapsed`; `None`
    /// when nothing elapsed.
    #[must_use]
    #[expect(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        reason = "CPU shares need only a few significant digits"
    )]
    pub fn from_ticks(ticks: u64, ticks_per_second: u32, elapsed: Duration) -> Option<Self> {
        if ticks_per_second == 0 || elapsed.is_zero() {
            return None;
        }
        let busy_seconds = ticks as f64 / f64::from(ticks_per_second);
        Some(Self((busy_seconds / elapsed.as_secs_f64() * 100.0) as f32))
    }

    #[must_use]
    pub const fn get(self) -> f32 {
        self.0
    }
}

impl Display for CpuPercent {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        write!(formatter, "{:.1}%", self.0)
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
#[error("a CPU share is a finite, non-negative percentage")]
pub struct CpuPercentError;

/// An amount of memory, formatted in binary units such as `12.3 MiB`.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct MemoryBytes(u64);

impl MemoryBytes {
    pub const KIB: Self = Self(1024);
    pub const MIB: Self = Self(1024 * 1024);
    pub const GIB: Self = Self(1024 * 1024 * 1024);

    #[must_use]
    pub const fn new(bytes: u64) -> Self {
        Self(bytes)
    }

    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }

    #[must_use]
    pub const fn saturating_add(self, other: Self) -> Self {
        Self(self.0.saturating_add(other.0))
    }

    #[must_use]
    pub const fn saturating_mul(self, factor: u64) -> Self {
        Self(self.0.saturating_mul(factor))
    }

    /// How much more this is than `earlier`, negative when it is less.
    #[must_use]
    pub fn change_since(self, earlier: Self) -> MemoryChange {
        let change = i128::from(self.0) - i128::from(earlier.0);
        MemoryChange(i64::try_from(change).unwrap_or(if change < 0 { i64::MIN } else { i64::MAX }))
    }
}

impl Display for MemoryBytes {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        ByteCount(self.0).fmt(formatter)
    }
}

/// Formats an amount of bytes to a few significant digits in binary units, such as `10.0 MiB`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct ByteCount(pub(crate) u64);

impl Display for ByteCount {
    #[expect(
        clippy::cast_precision_loss,
        reason = "byte counts are displayed to a few significant digits"
    )]
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        let bytes = self.0 as f64;
        if self.0 >= MemoryBytes::GIB.0 {
            write!(formatter, "{:.2} GiB", bytes / MemoryBytes::GIB.0 as f64)
        } else if self.0 >= MemoryBytes::MIB.0 {
            write!(formatter, "{:.1} MiB", bytes / MemoryBytes::MIB.0 as f64)
        } else if self.0 >= MemoryBytes::KIB.0 {
            write!(formatter, "{:.1} KiB", bytes / MemoryBytes::KIB.0 as f64)
        } else {
            write!(formatter, "{} B", self.0)
        }
    }
}

/// A signed difference between two amounts of memory, formatted with its sign, such as
/// `+1.20 GiB`.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct MemoryChange(i64);

impl MemoryChange {
    #[must_use]
    pub const fn bytes(self) -> i64 {
        self.0
    }

    #[must_use]
    pub const fn magnitude(self) -> MemoryBytes {
        MemoryBytes(self.0.unsigned_abs())
    }
}

impl Display for MemoryChange {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        let sign = if self.0 < 0 { '-' } else { '+' };
        write!(formatter, "{sign}{}", self.magnitude())
    }
}

/// A Linux process identifier.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct ProcessId(u32);

impl ProcessId {
    #[must_use]
    pub const fn new(pid: u32) -> Self {
        Self(pid)
    }

    #[must_use]
    pub const fn get(self) -> u32 {
        self.0
    }
}

impl Display for ProcessId {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        Display::fmt(&self.0, formatter)
    }
}

/// A process's command name as the kernel records it, at most 64 bytes, with control characters
/// shown as `?`.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct ProcessCommand(String);

impl ProcessCommand {
    pub const BYTES_MAX: usize = 64;

    #[must_use]
    pub fn new(mut value: String) -> Self {
        if value.len() > Self::BYTES_MAX {
            let mut end = Self::BYTES_MAX;
            while !value.is_char_boundary(end) {
                end -= 1;
            }
            value.truncate(end);
        }
        if value.chars().any(char::is_control) {
            value = value.chars().map(printable).collect();
        }
        Self(value)
    }
}

fn printable(character: char) -> char {
    if character.is_control() {
        '?'
    } else {
        character
    }
}

impl AsRef<str> for ProcessCommand {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl Display for ProcessCommand {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// What a recording was started to do.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResourceMonitorPlan {
    pub id: ResourceMonitorId,
    pub label: Option<ResourceMonitorLabel>,
    pub started_at: MonitorTime,
    pub schedule: ResourceMonitorSchedule,
}

impl ResourceMonitorPlan {
    #[must_use]
    pub fn deadline(&self) -> MonitorTime {
        self.started_at.saturating_add(self.schedule.duration())
    }

    /// When the sample after one taken at `now` is due: the next interval since the start, or the
    /// deadline when that comes first, and at most one interval after `now`, as when the clock
    /// stepped back before the start.
    #[must_use]
    pub fn next_sample_at(&self, now: MonitorTime) -> MonitorTime {
        let interval = self.schedule.interval();
        let interval_micros = interval.as_micros().max(1);
        let elapsed_micros = now.saturating_duration_since(self.started_at).as_micros();
        let intervals = elapsed_micros / interval_micros + 1;
        let offset = u64::try_from(intervals.saturating_mul(interval_micros)).unwrap_or(u64::MAX);
        self.started_at
            .saturating_add(Duration::from_micros(offset))
            .min(self.deadline())
            .min(now.saturating_add(interval))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ResourceMonitorEndReason {
    /// It reached its deadline.
    Finished,
    Stopped,
    /// Sampling stopped short without a stop: the server was down when its deadline passed, or
    /// the recording grew as large as the server keeps one.
    Interrupted,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ResourceMonitorEnding {
    pub reason: ResourceMonitorEndReason,
    pub ended_at: MonitorTime,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ResourceMonitorState {
    Running,
    Finished,
    Stopped,
    Interrupted,
}

impl ResourceMonitorState {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Finished => "finished",
            Self::Stopped => "stopped",
            Self::Interrupted => "interrupted",
        }
    }
}

impl Display for ResourceMonitorState {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// A recording as its file holds it, without its samples.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResourceMonitor {
    pub plan: ResourceMonitorPlan,
    /// Absent while it runs, or while the server that ran it is down.
    pub ending: Option<ResourceMonitorEnding>,
    pub sample_count: u32,
    pub last_sample_at: Option<MonitorTime>,
}

impl ResourceMonitor {
    #[must_use]
    pub const fn state(&self) -> ResourceMonitorState {
        match self.ending {
            None => ResourceMonitorState::Running,
            Some(ResourceMonitorEnding { reason, .. }) => match reason {
                ResourceMonitorEndReason::Finished => ResourceMonitorState::Finished,
                ResourceMonitorEndReason::Stopped => ResourceMonitorState::Stopped,
                ResourceMonitorEndReason::Interrupted => ResourceMonitorState::Interrupted,
            },
        }
    }
}

/// Formats as one line, such as `a1b2c3d4 running "label" started 2026-11-08T10:00:00Z deadline
/// 2026-11-08T12:00:00Z every 30s, 12 samples`.
impl Display for ResourceMonitor {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        write!(formatter, "{} {}", self.plan.id, self.state())?;
        if let Some(label) = &self.plan.label {
            write!(formatter, " \"{label}\"")?;
        }
        write!(formatter, " started {}", self.plan.started_at)?;
        match self.ending {
            Some(ending) => write!(formatter, " ended {}", ending.ended_at)?,
            None => write!(formatter, " deadline {}", self.plan.deadline())?,
        }
        write!(
            formatter,
            " every {}, {} {}",
            CompactDuration(self.plan.schedule.interval()),
            self.sample_count,
            plural(self.sample_count, "sample", "samples")
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_eight_lowercase_hexadecimal_digits() {
        assert_eq!(ResourceMonitorId::from_bits(0xa1).as_ref(), "000000a1");
        assert!(ResourceMonitorId::try_new("deadbeef".to_owned()).is_ok());
        for invalid in ["DEADBEEF", "deadbee", "deadbeef0", "deadbeeg", ""] {
            assert!(
                ResourceMonitorId::try_new(invalid.to_owned()).is_err(),
                "{invalid}"
            );
        }
    }

    #[test]
    fn labels_refuse_characters_that_would_disguise_them() {
        assert!(ResourceMonitorLabel::try_new("tmux audit ✓".to_owned()).is_ok());
        assert!(ResourceMonitorLabel::try_new("a".repeat(64)).is_ok());
        for invalid in [
            String::new(),
            "a".repeat(65),
            "say \"hi\"".to_owned(),
            "line\nbreak".to_owned(),
            "abc\u{202e}fed".to_owned(),
            "isolated\u{2066}text\u{2069}".to_owned(),
            "mark\u{200f}".to_owned(),
        ] {
            assert!(
                ResourceMonitorLabel::try_new(invalid.clone()).is_err(),
                "{invalid:?}"
            );
        }
    }

    #[test]
    fn listings_agree_in_number_with_their_sample_count() {
        let mut monitor = ResourceMonitor {
            plan: ResourceMonitorPlan {
                id: ResourceMonitorId::from_bits(0xa1),
                label: None,
                started_at: MonitorTime::from_unix_micros(0),
                schedule: ResourceMonitorSchedule::try_new(Duration::from_hours(1), None).unwrap(),
            },
            ending: None,
            sample_count: 1,
            last_sample_at: None,
        };
        assert!(
            monitor.to_string().ends_with("every 30s, 1 sample"),
            "{monitor}"
        );
        monitor.sample_count = 2;
        assert!(
            monitor.to_string().ends_with("every 30s, 2 samples"),
            "{monitor}"
        );
    }

    #[test]
    fn schedules_stay_within_their_bounds() {
        let schedule = |duration: u64, interval: Option<u64>| {
            ResourceMonitorSchedule::try_new(
                Duration::from_secs(duration),
                interval.map(Duration::from_secs),
            )
        };
        assert_eq!(
            schedule(7200, None).unwrap().interval(),
            Duration::from_secs(30)
        );
        assert_eq!(
            schedule(86_400, None).unwrap().interval(),
            Duration::from_secs(60)
        );
        assert_eq!(
            schedule(59, None),
            Err(ResourceMonitorScheduleError::Duration)
        );
        assert_eq!(
            schedule(86_401, None),
            Err(ResourceMonitorScheduleError::Duration)
        );
        assert_eq!(
            schedule(600, Some(4)),
            Err(ResourceMonitorScheduleError::Interval)
        );
        assert_eq!(
            schedule(120, Some(300)),
            Err(ResourceMonitorScheduleError::IntervalExceedsDuration)
        );
        assert_eq!(
            schedule(86_400, Some(30)),
            Err(ResourceMonitorScheduleError::TooManyIntervals)
        );
        assert!(schedule(7200, Some(5)).is_ok());
    }

    #[test]
    fn samples_fall_on_the_interval_grid_and_end_at_the_deadline() {
        let plan = ResourceMonitorPlan {
            id: ResourceMonitorId::from_bits(1),
            label: None,
            started_at: MonitorTime::from_unix_micros(1_000_000),
            schedule: ResourceMonitorSchedule::try_new(
                Duration::from_secs(70),
                Some(Duration::from_secs(30)),
            )
            .unwrap(),
        };
        let at = |millis: i64| MonitorTime::from_unix_micros(1_000_000 + millis * 1000);
        assert_eq!(plan.next_sample_at(at(0)), at(30_000));
        assert_eq!(plan.next_sample_at(at(30_200)), at(60_000));
        assert_eq!(plan.next_sample_at(at(61_000)), at(70_000));
        assert_eq!(plan.next_sample_at(at(500_000)), at(70_000));
        assert_eq!(plan.next_sample_at(at(-3_600_000)), at(-3_570_000));
    }

    #[test]
    fn values_format_compactly() {
        assert_eq!(MemoryBytes::new(512).to_string(), "512 B");
        assert_eq!(
            MemoryBytes::new(12 * 1024 * 1024 + 300_000).to_string(),
            "12.3 MiB"
        );
        assert_eq!(MemoryBytes::GIB.saturating_mul(3).to_string(), "3.00 GiB");
        assert_eq!(
            MemoryBytes::MIB.change_since(MemoryBytes::GIB).to_string(),
            "-1023.0 MiB"
        );
        assert_eq!(
            CompactDuration(Duration::from_mins(90)).to_string(),
            "1h30m"
        );
        assert_eq!(CompactDuration(Duration::from_secs(45)).to_string(), "45s");
        assert_eq!(
            MonitorTime::from_unix_micros(1_794_150_000_500_000).to_string(),
            "2026-11-08T15:00:00Z"
        );
        assert_eq!(
            CpuPercent::from_ticks(150, 100, Duration::from_secs(3))
                .unwrap()
                .to_string(),
            "50.0%"
        );
        assert_eq!(
            ProcessCommand::new("tmux: server\u{7}".to_owned()).as_ref(),
            "tmux: server?"
        );
    }
}
