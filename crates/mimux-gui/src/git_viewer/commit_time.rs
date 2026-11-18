//! Reads the From and Until bounds of a commit search, written in local time.

use gtl_models::{diffs::CommitTimeRange, timestamps::MachineTimestamp};

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum CommitTimeError {
    #[error("Enter From as a local date and time, such as 2026-10-04 09:00.")]
    From,
    #[error("Enter Until as a local date and time, such as 2026-10-04 18:00.")]
    Until,
    #[error("Until must be at or after From.")]
    Order,
}

/// The range between `from` and `until`, each empty or a local date with an optional time,
/// read in `zone`. A date alone means its first moment.
///
/// # Errors
///
/// Returns which bound did not read as a date, or that the bounds are out of order.
pub fn parse_range(
    from: &str,
    until: &str,
    zone: &jiff::tz::TimeZone,
) -> Result<CommitTimeRange, CommitTimeError> {
    let from = parse_bound(from, zone).map_err(|()| CommitTimeError::From)?;
    let until = parse_bound(until, zone).map_err(|()| CommitTimeError::Until)?;
    CommitTimeRange::new(from, until).map_err(|_| CommitTimeError::Order)
}

fn parse_bound(text: &str, zone: &jiff::tz::TimeZone) -> Result<Option<MachineTimestamp>, ()> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let civil = text
        .parse::<jiff::civil::DateTime>()
        .or_else(|_| {
            text.parse::<jiff::civil::Date>()
                .map(|date| date.to_datetime(jiff::civil::Time::midnight()))
        })
        .map_err(|_| ())?;
    let instant = zone
        .to_ambiguous_zoned(civil)
        .unambiguous()
        .map_err(|_| ())?
        .timestamp();
    MachineTimestamp::from_unix_seconds(instant.as_second())
        .map(Some)
        .map_err(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_dates_and_times_bound_the_range() {
        let zone = jiff::tz::TimeZone::fixed(jiff::tz::offset(-3));

        let range = parse_range("2026-10-04", "2026-10-04 18:30", &zone).unwrap();

        assert_eq!(range.from().unwrap().instant().as_second(), 1_791_082_800);
        assert_eq!(
            range.until().unwrap().instant().as_second(),
            1_791_082_800 + 18 * 3_600 + 30 * 60
        );
        assert_eq!(
            parse_range("", "", &zone).unwrap(),
            CommitTimeRange::default()
        );
    }

    #[test]
    fn unreadable_or_reversed_bounds_say_which() {
        let zone = jiff::tz::TimeZone::UTC;

        assert_eq!(parse_range("soon", "", &zone), Err(CommitTimeError::From));
        assert_eq!(parse_range("", "later", &zone), Err(CommitTimeError::Until));
        assert_eq!(
            parse_range("2026-10-05", "2026-10-04", &zone),
            Err(CommitTimeError::Order)
        );
    }
}
