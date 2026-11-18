use std::{fmt, str::FromStr};

use jiff::{Timestamp, fmt::temporal::Pieces, tz::Offset};

use crate::AppDate;

/// Stores one task instant and its numeric offset with second precision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TaskTimestamp {
    timestamp: Timestamp,
    offset: Offset,
}

impl TaskTimestamp {
    /// Truncates an external instant to the task timestamp precision in UTC.
    ///
    /// # Errors
    ///
    /// Returns [`TaskTimestampError`] when the instant cannot be represented at second precision.
    pub fn from_timestamp(timestamp: Timestamp) -> Result<Self, TaskTimestampError> {
        Self::from_timestamp_at_offset(timestamp, Offset::UTC)
    }

    /// Truncates an external instant and retains the supplied numeric offset.
    ///
    /// # Errors
    ///
    /// Returns [`TaskTimestampError`] when the instant cannot be represented at second precision.
    pub fn from_timestamp_at_offset(
        timestamp: Timestamp,
        offset: Offset,
    ) -> Result<Self, TaskTimestampError> {
        let timestamp = Timestamp::from_second(timestamp.as_second())
            .map_err(|_| TaskTimestampError::new(&timestamp.to_string()))?;
        Ok(Self { timestamp, offset })
    }

    /// Formats the instant at its stored numeric offset using strftime syntax.
    pub(crate) fn format(self, pattern: &str) -> Result<String, jiff::Error> {
        jiff::fmt::strtime::format(
            pattern,
            &self.timestamp.to_zoned(self.offset.to_time_zone()),
        )
    }

    /// Creates midnight UTC on an application date.
    pub fn at_midnight_utc(date: AppDate) -> Result<Self, TaskTimestampError> {
        format!("{date}T00:00:00Z").parse()
    }

    /// Returns the timestamp's civil date at its stored offset.
    #[must_use]
    pub fn date(self) -> AppDate {
        AppDate::from_jiff(self.offset.to_datetime(self.timestamp).date())
    }
}

impl FromStr for TaskTimestamp {
    type Err = TaskTimestampError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        let timestamp = raw
            .parse::<Timestamp>()
            .map_err(|_| TaskTimestampError::new(raw))?;
        let offset = Pieces::parse(raw)
            .ok()
            .and_then(|pieces| pieces.to_numeric_offset())
            .ok_or_else(|| TaskTimestampError::new(raw))?;
        let canonical = Self::from_timestamp_at_offset(timestamp, offset)?;
        let is_canonical =
            display_equals(&canonical, raw) || (raw.len() == 20 && display_equals(&timestamp, raw));
        if !is_canonical {
            return Err(TaskTimestampError::new(raw));
        }
        Ok(canonical)
    }
}

struct ExpectedTextSink<'expected> {
    remainder: &'expected str,
    mismatched: bool,
}

impl fmt::Write for ExpectedTextSink<'_> {
    fn write_str(&mut self, chunk: &str) -> fmt::Result {
        if let Some(rest) = self.remainder.strip_prefix(chunk) {
            self.remainder = rest;
            Ok(())
        } else {
            self.mismatched = true;
            Err(fmt::Error)
        }
    }
}

fn display_equals(value: &impl fmt::Display, expected: &str) -> bool {
    let mut sink = ExpectedTextSink {
        remainder: expected,
        mismatched: false,
    };
    let write_result = fmt::Write::write_fmt(&mut sink, format_args!("{value}"));
    write_result.is_ok() && !sink.mismatched && sink.remainder.is_empty()
}

impl TryFrom<&str> for TaskTimestamp {
    type Error = TaskTimestampError;

    fn try_from(raw: &str) -> Result<Self, Self::Error> {
        raw.parse()
    }
}

impl TryFrom<String> for TaskTimestamp {
    type Error = TaskTimestampError;

    fn try_from(raw: String) -> Result<Self, Self::Error> {
        raw.parse()
    }
}

impl fmt::Display for TaskTimestamp {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        Pieces::from((self.timestamp, self.offset)).fmt(formatter)
    }
}

/// Reports a task timestamp outside the canonical RFC 3339 second-precision format.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error(
    "invalid task timestamp {raw:?}; expected YYYY-MM-DDTHH:MM:SS with Z or a +HH:MM/-HH:MM offset"
)]
pub struct TaskTimestampError {
    raw: String,
}

impl TaskTimestampError {
    fn new(raw: &str) -> Self {
        Self {
            raw: raw.to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn accepts(raw: &str) -> bool {
        raw.parse::<TaskTimestamp>().is_ok()
    }

    #[test]
    fn canonical_utc_form_is_accepted() {
        assert!(accepts("2026-10-08T12:30:00Z"));
    }

    #[test]
    fn canonical_numeric_offsets_are_accepted() {
        assert!(accepts("2026-10-08T12:30:00+02:00"));
        assert!(accepts("2026-10-08T12:30:00-03:00"));
    }

    #[test]
    fn zero_numeric_offset_follows_existing_canonical_rule() {
        assert!(accepts("2026-10-08T12:30:00+00:00"));
    }

    #[test]
    fn fractional_seconds_are_rejected() {
        assert!(!accepts("2026-10-08T12:30:00.000Z"));
        assert!(!accepts("2026-10-08T12:30:00.5+02:00"));
    }

    #[test]
    fn lowercase_separators_and_designator_are_rejected() {
        assert!(!accepts("2026-10-08t12:30:00Z"));
        assert!(!accepts("2026-10-08T12:30:00z"));
    }

    #[test]
    fn trailing_garbage_is_rejected() {
        assert!(!accepts("2026-10-08T12:30:00Zjunk"));
        assert!(!accepts("2026-10-08T12:30:00+02:00junk"));
    }

    #[test]
    fn display_equals_accepts_only_exact_output() {
        assert!(display_equals(&"abc", "abc"));
        assert!(!display_equals(&"ab", "abc"));
        assert!(!display_equals(&"abcd", "abc"));
        assert!(!display_equals(&"abx", "abc"));
    }

    #[test]
    fn display_equals_compares_across_multiple_written_chunks() {
        struct Pair;

        impl fmt::Display for Pair {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(formatter, "left")?;
                write!(formatter, "-")?;
                write!(formatter, "right")
            }
        }

        assert!(display_equals(&Pair, "left-right"));
        assert!(!display_equals(&Pair, "left-wrong"));
        assert!(!display_equals(&Pair, "left-right!"));
    }
}
