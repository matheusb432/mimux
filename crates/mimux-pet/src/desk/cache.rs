//! When Clawd warns that a session's prompt cache is about to go cold: an idle session whose
//! hour-long cache holds more than 120k tokens of context and has ten minutes or less left. A
//! smaller context is cheap to cache again, a five-minute cache is always that close, so neither
//! warns, and a session that is gone has no fresh report to warn from.

use std::{
    collections::BTreeMap,
    time::{Duration, SystemTime},
};

use crate::{
    director::CacheAlert,
    report::{Activity, CacheTtl, Report, SessionId, WorkKind},
};

const WARNING_LEAD: Duration = Duration::from_mins(10);
const WARNING_CONTEXT_TOKENS_THRESHOLD: u64 = 120_000;

pub fn is_cooling(report: &Report, now: SystemTime) -> bool {
    report.activity_shown() == Activity::Idle
        && report.cache.is_some_and(|cache| {
            cache.ttl == CacheTtl::OneHour
                && cache.context_tokens > WARNING_CONTEXT_TOKENS_THRESHOLD
                && cache
                    .expires_at
                    .duration_since(now)
                    .is_ok_and(|time_left| !time_left.is_zero() && time_left <= WARNING_LEAD)
        })
}

/// Asking outranks the warning: Clawd warns only while no session asks.
pub fn cache_alert(reports: &BTreeMap<SessionId, Report>, now: SystemTime) -> CacheAlert {
    let is_any_asking = reports.values().any(is_asking);
    if !is_any_asking && reports.values().any(|report| is_cooling(report, now)) {
        CacheAlert::Cooling
    } else {
        CacheAlert::Quiet
    }
}

pub(super) fn is_asking(report: &Report) -> bool {
    report.question.is_some()
        || report.activity
            == (Activity::Working {
                work: WorkKind::Asking,
            })
}

#[cfg(test)]
mod tests {
    use std::time::UNIX_EPOCH;

    use super::*;
    use crate::report::PromptCache;

    const MINUTE: Duration = Duration::from_mins(1);

    fn now() -> SystemTime {
        UNIX_EPOCH + Duration::from_hours(500_000)
    }

    fn idle_with_cache(ttl: CacheTtl, expires_at: SystemTime) -> Report {
        idle_with_context(ttl, expires_at, WARNING_CONTEXT_TOKENS_THRESHOLD + 1)
    }

    fn idle_with_context(ttl: CacheTtl, expires_at: SystemTime, context_tokens: u64) -> Report {
        Report {
            cache: Some(PromptCache {
                ttl,
                expires_at,
                context_tokens,
            }),
            ..Report::idle()
        }
    }

    fn sessions(
        reports: impl IntoIterator<Item = (&'static str, Report)>,
    ) -> BTreeMap<SessionId, Report> {
        reports
            .into_iter()
            .map(|(stem, report)| (SessionId::parse(stem).unwrap(), report))
            .collect()
    }

    #[test]
    fn an_idle_hour_cache_warns_within_its_last_ten_minutes() {
        let warns_with = |time_left| {
            is_cooling(
                &idle_with_cache(CacheTtl::OneHour, now() + time_left),
                now(),
            )
        };

        assert!(warns_with(WARNING_LEAD));
        assert!(warns_with(Duration::from_millis(1)));
        assert!(!warns_with(WARNING_LEAD + Duration::from_millis(1)));
        assert!(!warns_with(Duration::ZERO));
    }

    #[test]
    fn a_cache_already_cold_or_never_warm_does_not_warn() {
        assert!(!is_cooling(
            &idle_with_cache(CacheTtl::OneHour, now() - MINUTE),
            now()
        ));
        assert!(!is_cooling(&Report::idle(), now()));
    }

    #[test]
    fn a_cache_holding_no_more_than_the_threshold_does_not_warn() {
        let expires_at = now() + 8 * MINUTE;

        assert!(!is_cooling(
            &idle_with_context(
                CacheTtl::OneHour,
                expires_at,
                WARNING_CONTEXT_TOKENS_THRESHOLD
            ),
            now()
        ));
        assert!(is_cooling(
            &idle_with_context(
                CacheTtl::OneHour,
                expires_at,
                WARNING_CONTEXT_TOKENS_THRESHOLD + 1
            ),
            now()
        ));
    }

    #[test]
    fn a_five_minute_cache_never_warns() {
        assert!(!is_cooling(
            &idle_with_cache(CacheTtl::FiveMinutes, now() + 3 * MINUTE),
            now()
        ));
    }

    #[test]
    fn a_session_running_a_turn_does_not_warn() {
        let working = Report {
            activity: Activity::Thinking,
            ..idle_with_cache(CacheTtl::OneHour, now() + 8 * MINUTE)
        };

        assert!(!is_cooling(&working, now()));
    }

    #[test]
    fn a_session_idle_while_its_agents_work_does_not_warn() {
        let delegating = Report {
            live_agent_count: 1,
            ..idle_with_cache(CacheTtl::OneHour, now() + 8 * MINUTE)
        };

        assert!(!is_cooling(&delegating, now()));
    }

    #[test]
    fn clawd_warns_while_any_session_cools_and_none_asks() {
        let cooling = idle_with_cache(CacheTtl::OneHour, now() + 8 * MINUTE);
        let warm = idle_with_cache(CacheTtl::OneHour, now() + 52 * MINUTE);
        let asking = Report {
            activity: Activity::Working {
                work: WorkKind::Asking,
            },
            ..Report::idle()
        };

        assert_eq!(
            cache_alert(
                &sessions([("orchard", cooling.clone()), ("harbor", warm.clone())]),
                now()
            ),
            CacheAlert::Cooling
        );
        assert_eq!(
            cache_alert(&sessions([("harbor", warm)]), now()),
            CacheAlert::Quiet
        );
        assert_eq!(
            cache_alert(&sessions([("orchard", cooling), ("nova", asking)]), now()),
            CacheAlert::Quiet
        );
    }
}
