use mimux_models::{
    REMOTE_HOST_WAKE_DURATION_USUAL, REMOTE_HOST_WAKE_WAIT_MAX, RemoteHostShutdownKind,
    RemoteHostSleepReason, RemoteHostTime, RemoteHostUnavailable, RemoteHostUnavailableCause,
    RemoteHostWakeProgress, RemoteHostWakeRefusal, sleep_hold::SleepHolds,
};

use crate::{Locale, td_string};

/// A moment as the reader's device shows it: its clock time, with its date unless it is today.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DeviceTime {
    pub date: Option<String>,
    pub time: String,
}

/// Says in `locale` what the serving box can tell about why `unavailable`'s host does not answer,
/// such as "tower has been asleep or off since 20:22", with its times as `device_time` shows them.
#[must_use]
pub fn host_unavailable_state(
    locale: Locale,
    unavailable: &RemoteHostUnavailable,
    device_time: impl Fn(RemoteHostTime) -> DeviceTime,
) -> String {
    let host = unavailable.host().as_ref();
    match (unavailable.cause(), unavailable.since().map(device_time)) {
        (RemoteHostUnavailableCause::NotAnswering, _) => {
            td_string!(locale, host_states.not_answering, host = host)
        }
        (RemoteHostUnavailableCause::AsleepOrOff, None) => {
            td_string!(locale, host_states.asleep_or_off, host = host)
        }
        (RemoteHostUnavailableCause::AsleepOrOff, Some(DeviceTime { date: None, time })) => {
            td_string!(
                locale,
                host_states.asleep_or_off_since,
                host = host,
                time = time.as_str()
            )
        }
        (
            RemoteHostUnavailableCause::AsleepOrOff,
            Some(DeviceTime {
                date: Some(date),
                time,
            }),
        ) => td_string!(
            locale,
            host_states.asleep_or_off_since_earlier,
            host = host,
            date = date.as_str(),
            time = time.as_str()
        ),
        (RemoteHostUnavailableCause::MimuxNotAnswering, _) => {
            td_string!(locale, host_states.mimux_not_answering, host = host)
        }
        (RemoteHostUnavailableCause::NetworkUnreachable, _) => {
            td_string!(locale, host_states.network_unreachable, host = host)
        }
        (
            cause @ (RemoteHostUnavailableCause::WentToSleep { .. }
            | RemoteHostUnavailableCause::ShutDown { .. }),
            since,
        ) => host_announced_state(locale, host, cause, since.as_ref()).unwrap_or_default(),
    }
}

/// States in `locale`, in a few words for a list, what the serving box last told about why
/// `unavailable`'s host did not answer, such as "tower asleep or off since 20:22".
#[must_use]
pub fn host_unavailable_brief(
    locale: Locale,
    unavailable: &RemoteHostUnavailable,
    device_time: impl Fn(RemoteHostTime) -> DeviceTime,
) -> String {
    let host = unavailable.host().as_ref();
    match (unavailable.cause(), unavailable.since().map(device_time)) {
        (RemoteHostUnavailableCause::NotAnswering, _) => {
            td_string!(locale, host_states.brief_not_answering, host = host)
        }
        (RemoteHostUnavailableCause::AsleepOrOff, None) => {
            td_string!(locale, host_states.brief_asleep_or_off, host = host)
        }
        (RemoteHostUnavailableCause::AsleepOrOff, Some(DeviceTime { date: None, time })) => {
            td_string!(
                locale,
                host_states.brief_asleep_or_off_since,
                host = host,
                time = time.as_str()
            )
        }
        (
            RemoteHostUnavailableCause::AsleepOrOff,
            Some(DeviceTime {
                date: Some(date),
                time,
            }),
        ) => td_string!(
            locale,
            host_states.brief_asleep_or_off_since_earlier,
            host = host,
            date = date.as_str(),
            time = time.as_str()
        ),
        (RemoteHostUnavailableCause::MimuxNotAnswering, _) => {
            td_string!(locale, host_states.brief_mimux_not_answering, host = host)
        }
        (RemoteHostUnavailableCause::NetworkUnreachable, _) => {
            td_string!(locale, host_states.brief_network_unreachable, host = host)
        }
        (
            cause @ (RemoteHostUnavailableCause::WentToSleep { .. }
            | RemoteHostUnavailableCause::ShutDown { .. }),
            since,
        ) => host_announced_state(locale, host, cause, since.as_ref()).unwrap_or_default(),
    }
}

/// Says in `locale` what `host` announced about going down, dated by `since` as the device shows
/// it, such as "tower went to sleep at 20:22 (idle)"; `None` for a cause the host did not
/// announce.
#[must_use]
pub fn host_announced_state(
    locale: Locale,
    host: &str,
    cause: RemoteHostUnavailableCause,
    since: Option<&DeviceTime>,
) -> Option<String> {
    let (date, time) = match since {
        None => (None, None),
        Some(DeviceTime { date, time }) => (date.as_deref(), Some(time.as_str())),
    };
    match cause {
        RemoteHostUnavailableCause::WentToSleep { reason } => {
            Some(went_to_sleep_state(locale, host, reason, date, time))
        }
        RemoteHostUnavailableCause::ShutDown { kind } => {
            Some(shut_down_state(locale, host, kind, date, time))
        }
        RemoteHostUnavailableCause::NotAnswering
        | RemoteHostUnavailableCause::AsleepOrOff
        | RemoteHostUnavailableCause::MimuxNotAnswering
        | RemoteHostUnavailableCause::NetworkUnreachable => None,
    }
}

/// Says in `locale` what keeps `host` awake, a sentence per hold, such as "tower stays awake
/// while a terminal there is in use, until about 15:02", with its times as `device_time` shows
/// them; none while nothing holds it.
#[must_use]
pub fn host_kept_awake_states(
    locale: Locale,
    host: &str,
    holds: SleepHolds,
    device_time: impl Fn(RemoteHostTime) -> DeviceTime,
) -> Vec<String> {
    let agents = holds.agents_working.map(|working| {
        td_string!(
            locale,
            host_states.kept_awake_agents,
            host = host,
            count = working.count().get()
        )
    });
    let terminal = holds.terminal_in_use_until.map(|until| {
        match device_time(RemoteHostTime::from_unix_millis(until.as_millisecond())) {
            DeviceTime { date: None, time } => td_string!(
                locale,
                host_states.kept_awake_terminal_until,
                host = host,
                time = time.as_str()
            ),
            DeviceTime {
                date: Some(date),
                time,
            } => td_string!(
                locale,
                host_states.kept_awake_terminal_until_date,
                host = host,
                date = date.as_str(),
                time = time.as_str()
            ),
        }
    });
    agents.into_iter().chain(terminal).collect()
}

fn went_to_sleep_state(
    locale: Locale,
    host: &str,
    reason: RemoteHostSleepReason,
    date: Option<&str>,
    time: Option<&str>,
) -> String {
    use RemoteHostSleepReason::{Idle, LidClosed, Requested, Unknown};
    match (reason, date, time) {
        (Idle, None, None) => td_string!(locale, host_states.went_to_sleep_idle, host = host),
        (Idle, None, Some(time)) => {
            td_string!(
                locale,
                host_states.went_to_sleep_idle_at,
                host = host,
                time = time
            )
        }
        (Idle, Some(date), time) => td_string!(
            locale,
            host_states.went_to_sleep_idle_earlier,
            host = host,
            date = date,
            time = time.unwrap_or_default()
        ),
        (LidClosed, None, None) => {
            td_string!(locale, host_states.went_to_sleep_lid_closed, host = host)
        }
        (LidClosed, None, Some(time)) => td_string!(
            locale,
            host_states.went_to_sleep_lid_closed_at,
            host = host,
            time = time
        ),
        (LidClosed, Some(date), time) => td_string!(
            locale,
            host_states.went_to_sleep_lid_closed_earlier,
            host = host,
            date = date,
            time = time.unwrap_or_default()
        ),
        (Requested | Unknown, None, None) => {
            td_string!(locale, host_states.went_to_sleep, host = host)
        }
        (Requested | Unknown, None, Some(time)) => {
            td_string!(
                locale,
                host_states.went_to_sleep_at,
                host = host,
                time = time
            )
        }
        (Requested | Unknown, Some(date), time) => td_string!(
            locale,
            host_states.went_to_sleep_earlier,
            host = host,
            date = date,
            time = time.unwrap_or_default()
        ),
    }
}

fn shut_down_state(
    locale: Locale,
    host: &str,
    kind: RemoteHostShutdownKind,
    date: Option<&str>,
    time: Option<&str>,
) -> String {
    use RemoteHostShutdownKind::{PowerOff, Reboot, Unknown};
    match (kind, date, time) {
        (PowerOff | Unknown, None, None) => td_string!(locale, host_states.shut_down, host = host),
        (PowerOff | Unknown, None, Some(time)) => {
            td_string!(locale, host_states.shut_down_at, host = host, time = time)
        }
        (PowerOff | Unknown, Some(date), time) => td_string!(
            locale,
            host_states.shut_down_earlier,
            host = host,
            date = date,
            time = time.unwrap_or_default()
        ),
        (Reboot, None, None) => td_string!(locale, host_states.restarting, host = host),
        (Reboot, None, Some(time)) => {
            td_string!(locale, host_states.restarting_at, host = host, time = time)
        }
        (Reboot, Some(date), time) => td_string!(
            locale,
            host_states.restarting_earlier,
            host = host,
            date = date,
            time = time.unwrap_or_default()
        ),
    }
}

/// A sleep's length in `locale`'s short words, such as "14 min" or "7 h 5 min", counting at least a
/// minute.
#[must_use]
pub fn host_sleep_duration(locale: Locale, asleep_for: std::time::Duration) -> String {
    let minutes = (asleep_for.as_secs() / 60).max(1);
    let (hours, minutes) = (minutes / 60, minutes % 60);
    match (hours, minutes) {
        (0, minutes) => td_string!(locale, host_states.duration_minutes, minutes = minutes),
        (hours, 0) => td_string!(locale, host_states.duration_hours, hours = hours),
        (hours, minutes) => td_string!(
            locale,
            host_states.duration_hours_minutes,
            hours = hours,
            minutes = minutes
        ),
    }
}

/// Says in `locale` when a host that announced its sleep woke and how long it slept, such as
/// "Woke at 20:36 after 14 min asleep".
#[must_use]
pub fn host_woke_message(
    locale: Locale,
    woke: &DeviceTime,
    asleep_for: std::time::Duration,
) -> String {
    let duration = host_sleep_duration(locale, asleep_for);
    match woke {
        DeviceTime { date: None, time } => td_string!(
            locale,
            connections.host_woke,
            time = time.as_str(),
            duration = duration.as_str()
        ),
        DeviceTime {
            date: Some(date),
            time,
        } => td_string!(
            locale,
            connections.host_woke_earlier,
            date = date.as_str(),
            time = time.as_str(),
            duration = duration.as_str()
        ),
    }
}

/// States in `locale`, in a few words for a list, when `host` last answered, such as "gus last
/// answered at 21:10".
#[must_use]
pub fn host_last_answered_brief(locale: Locale, host: &str, answered: &DeviceTime) -> String {
    match answered {
        DeviceTime { date: None, time } => td_string!(
            locale,
            host_states.brief_last_answered,
            host = host,
            time = time.as_str()
        ),
        DeviceTime {
            date: Some(date),
            time,
        } => td_string!(
            locale,
            host_states.brief_last_answered_earlier,
            host = host,
            date = date.as_str(),
            time = time.as_str()
        ),
    }
}

/// Says in `locale` when this box last reached a host, as a sentence, or `None` when it never has.
#[must_use]
pub fn host_last_reached_message(
    locale: Locale,
    last_reached: Option<&DeviceTime>,
) -> Option<String> {
    Some(match last_reached? {
        DeviceTime { date: None, time } => {
            td_string!(
                locale,
                terminal_errors.host_last_reached,
                time = time.as_str()
            )
        }
        DeviceTime {
            date: Some(date),
            time,
        } => td_string!(
            locale,
            terminal_errors.host_last_reached_earlier,
            date = date.as_str(),
            time = time.as_str()
        ),
    })
}

/// Whether [`host_unavailable_state`] already dates the outage, so a "Last reached" sentence beside
/// it would repeat a time.
#[must_use]
pub fn host_unavailable_state_dates_outage(unavailable: &RemoteHostUnavailable) -> bool {
    unavailable.cause().is_away() && unavailable.since().is_some()
}

/// Says in `locale` why `unavailable`'s host does not answer and when this box last reached it,
/// leaving the last contact out when the state already dates the outage.
#[must_use]
pub fn host_unavailable_message(
    locale: Locale,
    unavailable: &RemoteHostUnavailable,
    device_time: impl Fn(RemoteHostTime) -> DeviceTime,
) -> String {
    let state = host_unavailable_state(locale, unavailable, &device_time);
    let dated = host_unavailable_state_dates_outage(unavailable);
    let last_reached = unavailable.last_reached().map(&device_time);
    match host_last_reached_message(locale, last_reached.as_ref()).filter(|_| !dated) {
        Some(last_reached) => format!("{state}. {last_reached}"),
        None => format!("{state}."),
    }
}

/// Says in `locale` what state `unavailable`'s host is in, undated, as a headline above
/// [`host_away_since`], such as "tower is asleep or off" or "tower went to sleep (idle)".
#[must_use]
pub fn host_away_title(locale: Locale, unavailable: &RemoteHostUnavailable) -> String {
    let host = unavailable.host().as_ref();
    match unavailable.cause() {
        RemoteHostUnavailableCause::NotAnswering => {
            td_string!(locale, host_states.not_answering, host = host)
        }
        RemoteHostUnavailableCause::AsleepOrOff => {
            td_string!(locale, host_states.asleep_or_off, host = host)
        }
        RemoteHostUnavailableCause::MimuxNotAnswering => {
            td_string!(locale, host_states.mimux_not_answering, host = host)
        }
        RemoteHostUnavailableCause::NetworkUnreachable => {
            td_string!(locale, host_states.network_unreachable, host = host)
        }
        cause @ (RemoteHostUnavailableCause::WentToSleep { .. }
        | RemoteHostUnavailableCause::ShutDown { .. }) => {
            host_announced_state(locale, host, cause, None).unwrap_or_default()
        }
    }
}

/// Says in `locale` since when an away host has not answered, as the device shows `since`, and how
/// long ago that was, such as "Since 6:18 AM, 15 hours ago.".
#[must_use]
pub fn host_away_since(locale: Locale, since: &DeviceTime, elapsed: std::time::Duration) -> String {
    let elapsed = elapsed_ago(locale, elapsed);
    match since {
        DeviceTime { date: None, time } => td_string!(
            locale,
            host_away.since,
            time = time.as_str(),
            elapsed = elapsed.as_str()
        ),
        DeviceTime {
            date: Some(date),
            time,
        } => td_string!(
            locale,
            host_away.since_earlier,
            date = date.as_str(),
            time = time.as_str(),
            elapsed = elapsed.as_str()
        ),
    }
}

/// Says in `locale` that the screen shows data saved `elapsed` ago, such as "Showing data saved 3
/// hours ago".
#[must_use]
pub fn saved_data_age(locale: Locale, elapsed: std::time::Duration) -> String {
    let elapsed = elapsed_ago(locale, elapsed);
    td_string!(
        locale,
        connections.status_saved_data_age,
        elapsed = elapsed.as_str()
    )
}

/// Says in `locale` when the shown data was saved, as the device shows `saved_at`, and how long
/// ago that was, such as "Saved at 6:18 AM, 3 hours ago.".
#[must_use]
pub fn saved_data_saved_at(
    locale: Locale,
    saved_at: &DeviceTime,
    elapsed: std::time::Duration,
) -> String {
    let elapsed = elapsed_ago(locale, elapsed);
    match saved_at {
        DeviceTime { date: None, time } => td_string!(
            locale,
            connections.status_saved_data_at,
            time = time.as_str(),
            elapsed = elapsed.as_str()
        ),
        DeviceTime {
            date: Some(date),
            time,
        } => td_string!(
            locale,
            connections.status_saved_data_at_earlier,
            date = date.as_str(),
            time = time.as_str(),
            elapsed = elapsed.as_str()
        ),
    }
}

/// How long ago, in `locale`'s words, counting whole minutes below an hour, whole hours below a
/// day, and whole days after that.
fn elapsed_ago(locale: Locale, elapsed: std::time::Duration) -> String {
    const MINUTE_SECONDS: u64 = 60;
    const HOUR_SECONDS: u64 = 60 * MINUTE_SECONDS;
    const DAY_SECONDS: u64 = 24 * HOUR_SECONDS;
    match elapsed.as_secs() {
        seconds if seconds < MINUTE_SECONDS => {
            td_string!(locale, host_away.elapsed_under_minute).to_owned()
        }
        seconds if seconds < HOUR_SECONDS => td_string!(
            locale,
            host_away.elapsed_minutes,
            count = seconds / MINUTE_SECONDS
        ),
        seconds if seconds < DAY_SECONDS => td_string!(
            locale,
            host_away.elapsed_hours,
            count = seconds / HOUR_SECONDS
        ),
        seconds => td_string!(
            locale,
            host_away.elapsed_days,
            count = seconds / DAY_SECONDS
        ),
    }
}

/// Names in `locale` the rail's mark for an away `host` that holds `tab_count` tabs, such as
/// "tower, asleep or off, 3 tabs".
#[must_use]
pub fn host_away_shelf_mark_label(locale: Locale, host: &str, tab_count: usize) -> String {
    td_string!(locale, host_away.shelf_mark, host = host, count = tab_count)
}

/// Names in `locale` the drawer's row for an away `host` that runs `session_count` of the
/// project's sessions, such as "tower asleep or off, 2 sessions".
#[must_use]
pub fn host_away_drawer_row_label(locale: Locale, host: &str, session_count: usize) -> String {
    td_string!(
        locale,
        host_away.drawer_row,
        host = host,
        count = session_count
    )
}

/// Labels in `locale` the action that wakes `host`, such as "Wake tower".
#[must_use]
pub fn host_wake_label(locale: Locale, host: &str) -> String {
    td_string!(locale, host_wake.wake, host = host)
}

/// The expected wait while a computer wakes through the workspace or the home phone.
#[must_use]
pub fn host_wake_waiting_message(
    locale: Locale,
    host: &str,
    elapsed: std::time::Duration,
) -> String {
    if elapsed >= REMOTE_HOST_WAKE_DURATION_USUAL {
        let minutes = REMOTE_HOST_WAKE_WAIT_MAX.as_secs() / 60;
        td_string!(locale, host_wake.waiting_long, host = host, count = minutes)
    } else {
        td_string!(
            locale,
            host_wake.waiting,
            host = host,
            seconds = REMOTE_HOST_WAKE_DURATION_USUAL.as_secs()
        )
    }
}

/// Says in `locale` how waking `host` goes at `now`, which `sender`, the box asked to send its
/// wake packet, was asked for, such as "Waking tower… usually about 30 s"; a refusal names
/// `waker`, another box that can wake `host`, when there is one.
#[must_use]
pub fn host_wake_progress_message(
    locale: Locale,
    host: &str,
    sender: &str,
    waker: Option<&str>,
    progress: RemoteHostWakeProgress,
    now: RemoteHostTime,
) -> String {
    let minutes = REMOTE_HOST_WAKE_WAIT_MAX.as_secs() / 60;
    match progress {
        RemoteHostWakeProgress::Sending => td_string!(locale, host_wake.sending, host = host),
        RemoteHostWakeProgress::Waiting { .. } => {
            host_wake_waiting_message(locale, host, progress.waited(now).unwrap_or_default())
        }
        RemoteHostWakeProgress::Answered => td_string!(locale, host_wake.answered, host = host),
        RemoteHostWakeProgress::Refused(refusal) => {
            host_wake_refusal_message(locale, host, sender, waker, refusal)
        }
        RemoteHostWakeProgress::Failed => {
            td_string!(locale, host_wake.failed, host = host, sender = sender)
        }
        RemoteHostWakeProgress::TimedOut => {
            td_string!(locale, host_wake.timed_out, host = host, count = minutes)
        }
    }
}

/// Says in `locale` why `sender` cannot wake `host`, such as "gus isn't on tower's home network,
/// so it can't wake it.", naming `waker`, another box that answers and can, when there is one.
#[must_use]
pub fn host_wake_refusal_message(
    locale: Locale,
    host: &str,
    sender: &str,
    waker: Option<&str>,
    refusal: RemoteHostWakeRefusal,
) -> String {
    match (refusal, waker) {
        (RemoteHostWakeRefusal::OtherNetwork, Some(waker)) => td_string!(
            locale,
            host_wake.other_network_waker,
            host = host,
            sender = sender,
            waker = waker
        ),
        (RemoteHostWakeRefusal::OtherNetwork, None) => td_string!(
            locale,
            host_wake.other_network,
            host = host,
            sender = sender
        ),
        (RemoteHostWakeRefusal::NetworkUnknown, _) => td_string!(
            locale,
            host_wake.network_unknown,
            host = host,
            sender = sender
        ),
        (RemoteHostWakeRefusal::Unconfigured, _) => {
            td_string!(locale, host_wake.unconfigured, host = host, sender = sender)
        }
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::{RemoteHostUnavailableCause, sleep_hold::SleepHolds};
    use mimux_wire::terminal::TerminalRejection;

    use super::{
        DeviceTime, Locale, host_announced_state, host_away_drawer_row_label,
        host_away_shelf_mark_label, host_away_since, host_away_title, host_kept_awake_states,
        host_last_answered_brief, host_sleep_duration, host_unavailable_brief,
        host_unavailable_state, host_woke_message, saved_data_age, saved_data_saved_at,
    };
    use crate::{endpoint_errors::terminal_rejection_message, test_support::device_time};

    fn unavailable(
        cause: mimux_models::RemoteHostUnavailableCause,
        last_reached: Option<i64>,
        since: Option<i64>,
    ) -> mimux_models::RemoteHostUnavailable {
        let time = mimux_models::RemoteHostTime::from_unix_millis;
        mimux_models::RemoteHostUnavailable::new(
            mimux_models::RemoteHost::try_new("notebook".to_owned()).unwrap(),
            "ssh: connect to host notebook port 22: Connection timed out".to_owned(),
            cause,
            mimux_models::RemoteHostConnection::try_new(
                last_reached.map(time),
                last_reached.map(|_| time(9_000)),
                since.map(time),
            )
            .unwrap(),
        )
    }

    #[test]
    fn a_tab_on_an_unavailable_host_says_why_it_does_not_answer_and_when_it_was_reached() {
        use mimux_models::RemoteHostUnavailableCause;
        for (locale, cause, last_reached, since, expected) in [
            (
                Locale::en,
                RemoteHostUnavailableCause::NotAnswering,
                Some(5_000),
                None,
                "notebook isn't answering. Last reached at 20:22.",
            ),
            (
                Locale::pt_BR,
                RemoteHostUnavailableCause::NotAnswering,
                Some(5_000),
                None,
                "notebook não está respondendo. Último contato às 20:22.",
            ),
            (
                Locale::en,
                RemoteHostUnavailableCause::NotAnswering,
                Some(500),
                None,
                "notebook isn't answering. Last reached Nov 26 at 20:22.",
            ),
            (
                Locale::pt_BR,
                RemoteHostUnavailableCause::NotAnswering,
                Some(500),
                None,
                "notebook não está respondendo. Último contato em Nov 26 às 20:22.",
            ),
            (
                Locale::en,
                RemoteHostUnavailableCause::NotAnswering,
                None,
                None,
                "notebook isn't answering.",
            ),
            (
                Locale::pt_BR,
                RemoteHostUnavailableCause::NotAnswering,
                None,
                None,
                "notebook não está respondendo.",
            ),
        ] {
            let rejection =
                TerminalRejection::HostUnavailable(unavailable(cause, last_reached, since));
            assert_eq!(
                terminal_rejection_message(locale, &rejection, device_time),
                expected
            );
        }
    }

    #[test]
    fn a_host_that_announced_going_down_is_worded_with_its_reason_in_both_locales() {
        use mimux_models::{
            RemoteHostSleepReason::{Idle, LidClosed, Requested, Unknown},
            RemoteHostUnavailableCause::WentToSleep,
        };
        for (locale, cause, since, expected) in [
            (
                Locale::en,
                WentToSleep { reason: Idle },
                Some(6_000),
                "notebook went to sleep at 20:22 (idle)",
            ),
            (
                Locale::pt_BR,
                WentToSleep { reason: Idle },
                Some(6_000),
                "notebook entrou em suspensão às 20:22 por inatividade",
            ),
            (
                Locale::en,
                WentToSleep { reason: LidClosed },
                Some(6_000),
                "notebook went to sleep at 20:22 (lid closed)",
            ),
            (
                Locale::pt_BR,
                WentToSleep { reason: LidClosed },
                Some(500),
                "notebook entrou em suspensão em Nov 26 às 20:22 ao fechar a tampa",
            ),
            (
                Locale::en,
                WentToSleep { reason: Requested },
                Some(6_000),
                "notebook went to sleep at 20:22",
            ),
            (
                Locale::pt_BR,
                WentToSleep { reason: Unknown },
                Some(6_000),
                "notebook entrou em suspensão às 20:22",
            ),
            (
                Locale::en,
                WentToSleep { reason: Unknown },
                None,
                "notebook went to sleep",
            ),
        ] {
            let unavailable = unavailable(cause, None, since);
            assert_eq!(
                host_unavailable_state(locale, &unavailable, device_time),
                expected
            );
            assert_eq!(
                host_unavailable_brief(locale, &unavailable, device_time),
                expected,
                "an announcement is short enough for a list"
            );
        }
        let dated = unavailable(WentToSleep { reason: Idle }, Some(5_000), Some(6_000));
        assert_eq!(
            terminal_rejection_message(
                Locale::en,
                &TerminalRejection::HostUnavailable(dated),
                device_time
            ),
            "notebook went to sleep at 20:22 (idle).",
            "the tab leaves out a last contact the announcement already dates"
        );
        assert_eq!(
            host_announced_state(
                Locale::en,
                "notebook",
                RemoteHostUnavailableCause::AsleepOrOff,
                None
            ),
            None
        );
    }

    #[test]
    fn a_host_that_announced_its_shutdown_says_so_in_both_locales() {
        use mimux_models::{
            RemoteHostShutdownKind::{PowerOff, Reboot},
            RemoteHostUnavailableCause::ShutDown,
        };
        for (locale, cause, since, expected) in [
            (
                Locale::en,
                ShutDown { kind: PowerOff },
                Some(6_000),
                "notebook shut down at 20:22",
            ),
            (
                Locale::pt_BR,
                ShutDown { kind: PowerOff },
                Some(6_000),
                "notebook foi desligado às 20:22",
            ),
            (
                Locale::en,
                ShutDown { kind: Reboot },
                Some(500),
                "notebook began restarting Nov 26 at 20:22",
            ),
            (
                Locale::pt_BR,
                ShutDown { kind: Reboot },
                Some(6_000),
                "notebook começou a reiniciar às 20:22",
            ),
        ] {
            assert_eq!(
                host_unavailable_state(locale, &unavailable(cause, None, since), device_time),
                expected
            );
        }
    }

    #[test]
    fn an_away_hosts_title_leaves_the_time_to_its_since_line_in_both_locales() {
        use mimux_models::{
            RemoteHostShutdownKind::PowerOff,
            RemoteHostSleepReason::Idle,
            RemoteHostUnavailableCause::{AsleepOrOff, ShutDown, WentToSleep},
        };
        for (locale, cause, expected) in [
            (Locale::en, AsleepOrOff, "notebook is asleep or off"),
            (
                Locale::pt_BR,
                AsleepOrOff,
                "notebook está em suspensão ou desligado",
            ),
            (
                Locale::en,
                WentToSleep { reason: Idle },
                "notebook went to sleep (idle)",
            ),
            (
                Locale::pt_BR,
                ShutDown { kind: PowerOff },
                "notebook foi desligado",
            ),
        ] {
            assert_eq!(
                host_away_title(locale, &unavailable(cause, None, Some(6_000))),
                expected
            );
        }
    }

    #[test]
    fn an_away_hosts_since_line_says_how_long_ago_in_whole_units_in_both_locales() {
        let today = DeviceTime {
            date: None,
            time: "6:18 AM".to_owned(),
        };
        let earlier = DeviceTime {
            date: Some("Nov 26".to_owned()),
            time: "6:18".to_owned(),
        };
        let seconds = std::time::Duration::from_secs;
        for (locale, since, elapsed, expected) in [
            (
                Locale::en,
                &today,
                seconds(15 * 3_600 + 59 * 60),
                "Since 6:18 AM, 15 hours ago.",
            ),
            (
                Locale::pt_BR,
                &today,
                seconds(15 * 3_600),
                "Desde 6:18 AM, há 15 horas.",
            ),
            (
                Locale::en,
                &today,
                seconds(59),
                "Since 6:18 AM, less than a minute ago.",
            ),
            (
                Locale::pt_BR,
                &today,
                seconds(30),
                "Desde 6:18 AM, há menos de um minuto.",
            ),
            (
                Locale::en,
                &today,
                seconds(60),
                "Since 6:18 AM, 1 minute ago.",
            ),
            (
                Locale::pt_BR,
                &today,
                seconds(59 * 60),
                "Desde 6:18 AM, há 59 minutos.",
            ),
            (
                Locale::en,
                &today,
                seconds(3_600),
                "Since 6:18 AM, 1 hour ago.",
            ),
            (
                Locale::en,
                &earlier,
                seconds(2 * 86_400),
                "Since Nov 26 at 6:18, 2 days ago.",
            ),
            (
                Locale::pt_BR,
                &earlier,
                seconds(86_400),
                "Desde Nov 26 às 6:18, há 1 dia.",
            ),
        ] {
            assert_eq!(host_away_since(locale, since, elapsed), expected);
        }
    }

    #[test]
    fn saved_data_says_when_it_was_saved_and_how_long_ago_in_both_locales() {
        let today = DeviceTime {
            date: None,
            time: "6:18 AM".to_owned(),
        };
        let earlier = DeviceTime {
            date: Some("Nov 26".to_owned()),
            time: "6:18".to_owned(),
        };
        let seconds = std::time::Duration::from_secs;
        assert_eq!(
            saved_data_age(Locale::en, seconds(3 * 3_600)),
            "Showing data saved 3 hours ago"
        );
        assert_eq!(
            saved_data_age(Locale::pt_BR, seconds(30)),
            "Mostrando dados salvos há menos de um minuto"
        );
        for (locale, saved_at, elapsed, expected) in [
            (
                Locale::en,
                &today,
                seconds(3 * 3_600),
                "Saved at 6:18 AM, 3 hours ago.",
            ),
            (
                Locale::pt_BR,
                &today,
                seconds(5 * 60),
                "Salvos às 6:18 AM, há 5 minutos.",
            ),
            (
                Locale::en,
                &earlier,
                seconds(2 * 86_400),
                "Saved Nov 26 at 6:18, 2 days ago.",
            ),
            (
                Locale::pt_BR,
                &earlier,
                seconds(86_400),
                "Salvos em Nov 26 às 6:18, há 1 dia.",
            ),
        ] {
            assert_eq!(saved_data_saved_at(locale, saved_at, elapsed), expected);
        }
    }

    #[test]
    fn an_away_hosts_mark_and_drawer_row_count_in_both_locales() {
        assert_eq!(
            host_away_shelf_mark_label(Locale::en, "tower", 3),
            "tower, asleep or off, 3 tabs"
        );
        assert_eq!(
            host_away_shelf_mark_label(Locale::en, "tower", 1),
            "tower, asleep or off, 1 tab"
        );
        assert_eq!(
            host_away_shelf_mark_label(Locale::pt_BR, "tower", 3),
            "tower, em suspensão ou desligado, 3 abas"
        );
        assert_eq!(
            host_away_shelf_mark_label(Locale::pt_BR, "tower", 1),
            "tower, em suspensão ou desligado, 1 aba"
        );
        assert_eq!(
            host_away_drawer_row_label(Locale::en, "tower", 2),
            "tower asleep or off, 2 sessions"
        );
        assert_eq!(
            host_away_drawer_row_label(Locale::pt_BR, "tower", 1),
            "tower em suspensão ou desligado, 1 sessão"
        );
    }

    #[test]
    fn a_host_that_woke_says_when_and_how_long_it_slept_in_both_locales() {
        let minutes = |minutes| std::time::Duration::from_mins(minutes);
        let today = DeviceTime {
            date: None,
            time: "20:36".to_owned(),
        };
        assert_eq!(
            host_woke_message(Locale::en, &today, minutes(14)),
            "Woke at 20:36 after 14 min asleep"
        );
        assert_eq!(
            host_woke_message(Locale::pt_BR, &today, minutes(14)),
            "Acordou às 20:36 após 14 min em suspensão"
        );
        let earlier = DeviceTime {
            date: Some("Nov 26".to_owned()),
            time: "06:15".to_owned(),
        };
        assert_eq!(
            host_woke_message(Locale::en, &earlier, minutes(7 * 60 + 5)),
            "Woke Nov 26 at 06:15 after 7 h 5 min asleep"
        );
        assert_eq!(
            host_woke_message(Locale::pt_BR, &earlier, minutes(8 * 60)),
            "Acordou em Nov 26 às 06:15 após 8 h em suspensão"
        );
        assert_eq!(
            host_sleep_duration(Locale::en, std::time::Duration::from_secs(20)),
            "1 min",
            "a short sleep counts as a minute"
        );
    }

    #[test]
    fn what_keeps_a_host_awake_is_a_sentence_per_hold_in_both_locales() {
        let holds = SleepHolds {
            agents_working: std::num::NonZeroUsize::new(2)
                .map(mimux_models::agents::AgentsWorking::new),
            terminal_in_use_until: "2026-11-29T15:02:00Z".parse().ok(),
        };
        let today = |_| DeviceTime {
            date: None,
            time: "15:02".to_owned(),
        };
        assert_eq!(
            host_kept_awake_states(Locale::en, "tower", holds, today),
            [
                "tower stays awake while 2 agents work",
                "tower stays awake while a terminal there is in use, until about 15:02"
            ]
        );
        let one_agent = SleepHolds {
            agents_working: std::num::NonZeroUsize::new(1)
                .map(mimux_models::agents::AgentsWorking::new),
            terminal_in_use_until: None,
        };
        assert_eq!(
            host_kept_awake_states(Locale::pt_BR, "tower", one_agent, today),
            ["tower fica acordado enquanto 1 agente trabalha"]
        );
        let tomorrow = |_| DeviceTime {
            date: Some("Nov 30".to_owned()),
            time: "00:20".to_owned(),
        };
        let terminal = SleepHolds {
            agents_working: None,
            ..holds
        };
        assert_eq!(
            host_kept_awake_states(Locale::pt_BR, "tower", terminal, tomorrow),
            [
                "tower fica acordado enquanto um terminal nele está em uso, até cerca de Nov 30 às 00:20"
            ]
        );
        assert_eq!(
            host_kept_awake_states(Locale::en, "tower", SleepHolds::default(), today),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_tab_on_a_host_classified_as_gone_says_why_in_both_locales() {
        use mimux_models::RemoteHostUnavailableCause;
        for (locale, cause, last_reached, since, expected) in [
            (
                Locale::en,
                RemoteHostUnavailableCause::AsleepOrOff,
                Some(5_000),
                Some(6_000),
                "notebook has been asleep or off since 20:22.",
            ),
            (
                Locale::pt_BR,
                RemoteHostUnavailableCause::AsleepOrOff,
                Some(5_000),
                Some(6_000),
                "notebook está em suspensão ou desligado desde 20:22.",
            ),
            (
                Locale::en,
                RemoteHostUnavailableCause::AsleepOrOff,
                None,
                Some(500),
                "notebook has been asleep or off since Nov 26 at 20:22.",
            ),
            (
                Locale::pt_BR,
                RemoteHostUnavailableCause::AsleepOrOff,
                None,
                Some(500),
                "notebook está em suspensão ou desligado desde Nov 26 às 20:22.",
            ),
            (
                Locale::en,
                RemoteHostUnavailableCause::AsleepOrOff,
                None,
                None,
                "notebook is asleep or off.",
            ),
            (
                Locale::pt_BR,
                RemoteHostUnavailableCause::AsleepOrOff,
                None,
                None,
                "notebook está em suspensão ou desligado.",
            ),
            (
                Locale::en,
                RemoteHostUnavailableCause::MimuxNotAnswering,
                Some(5_000),
                Some(5_000),
                "notebook is on, but its Mimux isn't answering. Last reached at 20:22.",
            ),
            (
                Locale::pt_BR,
                RemoteHostUnavailableCause::MimuxNotAnswering,
                Some(5_000),
                Some(5_000),
                "notebook está ligado, mas o Mimux dele não responde. Último contato às 20:22.",
            ),
            (
                Locale::en,
                RemoteHostUnavailableCause::NetworkUnreachable,
                Some(5_000),
                None,
                "notebook can't be reached over the network. Last reached at 20:22.",
            ),
            (
                Locale::pt_BR,
                RemoteHostUnavailableCause::NetworkUnreachable,
                Some(5_000),
                None,
                "notebook não pode ser alcançado pela rede. Último contato às 20:22.",
            ),
        ] {
            let rejection =
                TerminalRejection::HostUnavailable(unavailable(cause, last_reached, since));
            assert_eq!(
                terminal_rejection_message(locale, &rejection, device_time),
                expected
            );
        }
    }

    #[test]
    fn a_host_states_why_it_is_gone_in_a_few_words_for_a_list_in_both_locales() {
        use mimux_models::RemoteHostUnavailableCause;
        for (locale, cause, since, expected) in [
            (
                Locale::en,
                RemoteHostUnavailableCause::AsleepOrOff,
                Some(6_000),
                "notebook asleep or off since 20:22",
            ),
            (
                Locale::pt_BR,
                RemoteHostUnavailableCause::AsleepOrOff,
                Some(6_000),
                "notebook em suspensão ou desligado desde 20:22",
            ),
            (
                Locale::en,
                RemoteHostUnavailableCause::AsleepOrOff,
                Some(500),
                "notebook asleep or off since Nov 26 at 20:22",
            ),
            (
                Locale::en,
                RemoteHostUnavailableCause::AsleepOrOff,
                None,
                "notebook asleep or off",
            ),
            (
                Locale::pt_BR,
                RemoteHostUnavailableCause::AsleepOrOff,
                None,
                "notebook em suspensão ou desligado",
            ),
            (
                Locale::en,
                RemoteHostUnavailableCause::NotAnswering,
                None,
                "notebook not answering",
            ),
            (
                Locale::pt_BR,
                RemoteHostUnavailableCause::NotAnswering,
                None,
                "notebook sem resposta",
            ),
            (
                Locale::en,
                RemoteHostUnavailableCause::MimuxNotAnswering,
                None,
                "notebook on, its Mimux not answering",
            ),
            (
                Locale::pt_BR,
                RemoteHostUnavailableCause::MimuxNotAnswering,
                None,
                "notebook ligado, com o Mimux sem resposta",
            ),
            (
                Locale::en,
                RemoteHostUnavailableCause::NetworkUnreachable,
                None,
                "notebook unreachable over the network",
            ),
            (
                Locale::pt_BR,
                RemoteHostUnavailableCause::NetworkUnreachable,
                None,
                "notebook sem acesso pela rede",
            ),
        ] {
            assert_eq!(
                host_unavailable_brief(locale, &unavailable(cause, None, since), device_time),
                expected
            );
        }
        let today = DeviceTime {
            date: None,
            time: "21:10".to_owned(),
        };
        let earlier = DeviceTime {
            date: Some("Nov 26".to_owned()),
            time: "21:10".to_owned(),
        };
        assert_eq!(
            host_last_answered_brief(Locale::en, "gus", &today),
            "gus last answered at 21:10"
        );
        assert_eq!(
            host_last_answered_brief(Locale::pt_BR, "gus", &today),
            "gus respondeu pela última vez às 21:10"
        );
        assert_eq!(
            host_last_answered_brief(Locale::en, "gus", &earlier),
            "gus last answered Nov 26 at 21:10"
        );
        assert_eq!(
            host_last_answered_brief(Locale::pt_BR, "gus", &earlier),
            "gus respondeu pela última vez em Nov 26 às 21:10"
        );
    }
}
