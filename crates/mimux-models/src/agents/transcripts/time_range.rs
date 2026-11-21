use jiff::{SignedDuration, Timestamp, Zoned, civil};
use thiserror::Error;

/// Which end of a [`TranscriptTimeRange`] a bound sets.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TranscriptTimeBound {
    Since,
    Until,
}

/// The sessions whose activity overlaps a span of time; an open end reaches as far as the
/// transcripts go.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct TranscriptTimeRange {
    since: Option<Timestamp>,
    until: Option<Timestamp>,
}

#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum TranscriptTimeRangeError {
    #[error(
        "{bound:?} {text:?} is not an age such as 90m, 24h, 7d or 2w, a date, or an RFC 3339 time"
    )]
    Unreadable {
        bound: TranscriptTimeBound,
        text: String,
    },
    #[error("the range starts after it ends")]
    Reversed,
}

const AGE_UNIT_MINUTE_SECONDS: i64 = 60;
const AGE_UNIT_HOUR_SECONDS: i64 = 60 * AGE_UNIT_MINUTE_SECONDS;
const AGE_UNIT_DAY_SECONDS: i64 = 24 * AGE_UNIT_HOUR_SECONDS;
const AGE_UNIT_WEEK_SECONDS: i64 = 7 * AGE_UNIT_DAY_SECONDS;

impl TranscriptTimeRange {
    pub fn try_new(
        since: Option<Timestamp>,
        until: Option<Timestamp>,
    ) -> Result<Self, TranscriptTimeRangeError> {
        if since.zip(until).is_some_and(|(since, until)| since > until) {
            return Err(TranscriptTimeRangeError::Reversed);
        }
        Ok(Self { since, until })
    }

    /// Reads each bound as an age before `now` (`90m`, `24h`, `7d`, `2w`), an RFC 3339
    /// time, or a date or local time in `now`'s time zone. A date starts the range at its first
    /// moment and ends it after its last.
    pub fn parse(
        since: Option<&str>,
        until: Option<&str>,
        now: &Zoned,
    ) -> Result<Self, TranscriptTimeRangeError> {
        Self::try_new(
            parse_optional_bound(since, TranscriptTimeBound::Since, now)?,
            parse_optional_bound(until, TranscriptTimeBound::Until, now)?,
        )
    }

    #[must_use]
    pub const fn since(&self) -> Option<Timestamp> {
        self.since
    }

    #[must_use]
    pub const fn until(&self) -> Option<Timestamp> {
        self.until
    }

    /// Whether a session active from `started_at` to `last_at` falls partly in the range.
    #[must_use]
    pub fn overlaps(&self, started_at: Timestamp, last_at: Timestamp) -> bool {
        self.since.is_none_or(|since| last_at >= since)
            && self.until.is_none_or(|until| started_at <= until)
    }
}

fn parse_optional_bound(
    text: Option<&str>,
    bound: TranscriptTimeBound,
    now: &Zoned,
) -> Result<Option<Timestamp>, TranscriptTimeRangeError> {
    let Some(text) = text else {
        return Ok(None);
    };
    parse_bound(text.trim(), bound, now)
        .map(Some)
        .ok_or_else(|| TranscriptTimeRangeError::Unreadable {
            bound,
            text: text.to_owned(),
        })
}

fn parse_bound(text: &str, bound: TranscriptTimeBound, now: &Zoned) -> Option<Timestamp> {
    if let Some(age) = parse_age(text) {
        return now.timestamp().checked_sub(age).ok();
    }
    if let Ok(timestamp) = text.parse::<Timestamp>() {
        return Some(timestamp);
    }
    let has_time = text.contains(['T', 't', ' ']);
    if !has_time && let Ok(date) = text.parse::<civil::Date>() {
        let date = match bound {
            TranscriptTimeBound::Since => date,
            TranscriptTimeBound::Until => date.tomorrow().ok()?,
        };
        return date
            .to_zoned(now.time_zone().clone())
            .ok()
            .map(|zoned| zoned.timestamp());
    }
    let local = text.parse::<civil::DateTime>().ok()?;
    local
        .to_zoned(now.time_zone().clone())
        .ok()
        .map(|zoned| zoned.timestamp())
}

fn parse_age(text: &str) -> Option<SignedDuration> {
    let unit_at = text.len().checked_sub(1)?;
    let (count, unit) = text.split_at_checked(unit_at)?;
    let unit_seconds = match unit {
        "m" => AGE_UNIT_MINUTE_SECONDS,
        "h" => AGE_UNIT_HOUR_SECONDS,
        "d" => AGE_UNIT_DAY_SECONDS,
        "w" => AGE_UNIT_WEEK_SECONDS,
        _ => return None,
    };
    if count.is_empty() || !count.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let seconds = count.parse::<i64>().ok()?.checked_mul(unit_seconds)?;
    Some(SignedDuration::from_secs(seconds))
}

#[cfg(test)]
mod tests {
    use jiff::tz::{Offset, TimeZone};

    use super::*;

    fn now() -> Zoned {
        "2026-11-21T12:00:00Z"
            .parse::<Timestamp>()
            .unwrap()
            .to_zoned(TimeZone::fixed(Offset::constant(-3)))
    }

    fn time(text: &str) -> Timestamp {
        text.parse().unwrap()
    }

    fn parse(
        since: Option<&str>,
        until: Option<&str>,
    ) -> Result<TranscriptTimeRange, TranscriptTimeRangeError> {
        TranscriptTimeRange::parse(since, until, &now())
    }

    #[test]
    fn ages_count_back_from_now() {
        for (age, expected) in [
            ("90m", "2026-11-21T10:30:00Z"),
            ("24h", "2026-11-20T12:00:00Z"),
            ("7d", "2026-11-14T12:00:00Z"),
            ("2w", "2026-11-07T12:00:00Z"),
        ] {
            assert_eq!(
                parse(Some(age), None).unwrap().since(),
                Some(time(expected)),
                "{age}"
            );
        }
    }

    #[test]
    fn dates_and_local_times_read_in_the_zone_of_now() {
        let range = parse(Some("2026-11-20"), Some("2026-11-20")).unwrap();
        assert_eq!(range.since(), Some(time("2026-11-20T03:00:00Z")));
        assert_eq!(range.until(), Some(time("2026-11-21T03:00:00Z")));
        assert_eq!(
            parse(Some("2026-11-20T08:00"), None).unwrap().since(),
            Some(time("2026-11-20T11:00:00Z"))
        );
        assert_eq!(
            parse(None, Some("2026-11-20T08:00:00+01:00"))
                .unwrap()
                .until(),
            Some(time("2026-11-20T07:00:00Z"))
        );
    }

    #[test]
    fn unreadable_or_reversed_bounds_are_refused() {
        for text in [
            "",
            "h",
            "-5h",
            "5y",
            "1.5h",
            "99999999999999999w",
            "yesterday",
        ] {
            assert_eq!(
                parse(Some(text), None),
                Err(TranscriptTimeRangeError::Unreadable {
                    bound: TranscriptTimeBound::Since,
                    text: text.to_owned()
                }),
                "{text}"
            );
        }
        assert_eq!(
            parse(Some("1h"), Some("2h")),
            Err(TranscriptTimeRangeError::Reversed)
        );
    }

    #[test]
    fn sessions_overlapping_the_range_match() {
        let range = parse(Some("2026-11-20"), Some("2026-11-20")).unwrap();
        let inside = |started: &str, last: &str| range.overlaps(time(started), time(last));
        assert!(inside("2026-11-19T00:00:00Z", "2026-11-20T04:00:00Z"));
        assert!(inside("2026-11-21T02:00:00Z", "2026-11-22T00:00:00Z"));
        assert!(!inside("2026-11-19T00:00:00Z", "2026-11-20T02:59:59Z"));
        assert!(!inside("2026-11-21T03:00:01Z", "2026-11-22T00:00:00Z"));
        assert!(
            TranscriptTimeRange::default()
                .overlaps(time("2000-01-01T00:00:00Z"), time("2000-01-01T00:00:00Z"))
        );
    }
}
