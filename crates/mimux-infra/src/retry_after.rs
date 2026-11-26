use std::time::Duration;

use reqwest::header::{HeaderMap, RETRY_AFTER};

const RETRY_AFTER_MAX: Duration = Duration::from_hours(24);

/// How long `headers` ask to wait, as seconds or an HTTP date, up to a day.
pub(crate) fn retry_after(headers: &HeaderMap, now: jiff::Timestamp) -> Option<Duration> {
    let value = headers.get(RETRY_AFTER)?.to_str().ok()?;
    let seconds = value.trim().parse::<u64>().ok().or_else(|| {
        let date = jiff::fmt::rfc2822::parse(value).ok()?.timestamp();
        u64::try_from((date.as_second() - now.as_second()).max(0)).ok()
    })?;
    Some(Duration::from_secs(seconds).min(RETRY_AFTER_MAX))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_reads_seconds_and_http_dates_up_to_a_day() {
        let now = "2026-10-09T03:00:00Z".parse().unwrap();
        let read = |value: &'static str| {
            let mut headers = HeaderMap::new();
            headers.insert(RETRY_AFTER, value.parse().unwrap());
            retry_after(&headers, now)
        };
        assert_eq!(read("0"), Some(Duration::ZERO));
        assert_eq!(
            read("Fri, 09 Oct 2026 03:30:00 GMT"),
            Some(Duration::from_mins(30))
        );
        assert_eq!(read("Fri, 09 Oct 2026 02:00:00 GMT"), Some(Duration::ZERO));
        assert_eq!(read("invalid"), None);
        assert_eq!(read("999999999"), Some(RETRY_AFTER_MAX));
        assert_eq!(retry_after(&HeaderMap::new(), now), None);
    }
}
