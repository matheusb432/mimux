//! Words and values that several tools' results share.

use std::{
    borrow::Cow,
    time::{SystemTime, UNIX_EPOCH},
};

use mimux_models::{
    RemoteHost, RemoteHostListing, RemoteHostSessions, RemoteHostTime, RemoteHostUnavailable,
    RemoteHostUnavailableCause, SessionName,
    agents::{AgentActivity, AgentHarness, AgentStatus, AgentTime, AgentTurnsTaken},
    terminal_activity::TerminalPaneId,
};

use crate::ToolError;

/// Keeps a host's failure reason, which can carry a whole SSH diagnostic, to one short line.
const REASON_CHARS_MAX: usize = 160;

pub(crate) const fn harness_name(harness: AgentHarness) -> &'static str {
    match harness {
        AgentHarness::ClaudeCode => "claude",
        AgentHarness::Codex => "codex",
    }
}

/// What an agent is doing, in one word.
pub(crate) const fn agent_state(agent: &AgentStatus) -> &'static str {
    match &agent.activity {
        _ if agent.silent_since.is_some() => "silent",
        AgentActivity::Working => "working",
        AgentActivity::Waiting(_) => "waiting",
        AgentActivity::Done(_) if agent.live_subagents > 0 => "delegating",
        AgentActivity::Done(_) if matches!(agent.turns_taken(), AgentTurnsTaken::None) => "idle",
        AgentActivity::Done(_) => "done",
        AgentActivity::Errored(_) => "failed",
    }
}

pub(crate) fn now() -> AgentTime {
    let micros = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            i64::try_from(elapsed.as_micros()).unwrap_or(i64::MAX)
        });
    AgentTime::from_unix_micros(micros)
}

/// A moment in UTC to the minute, with how far it lies from `now`, such as
/// `2026-11-08 17:00 UTC (in 2h 5m)`.
pub(crate) fn time_text(at: AgentTime, now: AgentTime) -> String {
    let absolute = jiff::Timestamp::from_microsecond(at.unix_micros()).map_or_else(
        |_| at.unix_micros().to_string(),
        |timestamp| timestamp.strftime("%Y-%m-%d %H:%M UTC").to_string(),
    );
    let seconds = (at.unix_micros() - now.unix_micros()) / 1_000_000;
    let distance = duration_text(seconds.unsigned_abs());
    if seconds >= 0 {
        format!("{absolute} (in {distance})")
    } else {
        format!("{absolute} ({distance} ago)")
    }
}

/// The two largest units of a duration, such as `3d 4h`, `2h 5m`, or `45s`.
fn duration_text(seconds: u64) -> String {
    let (days, hours, minutes) = (seconds / 86_400, seconds / 3_600 % 24, seconds / 60 % 60);
    match (days, hours, minutes) {
        (0, 0, 0) => format!("{seconds}s"),
        (0, 0, minutes) => format!("{minutes}m"),
        (0, hours, minutes) => format!("{hours}h {minutes}m"),
        (days, hours, _) => format!("{days}d {hours}h"),
    }
}

/// `text` on one line of at most [`REASON_CHARS_MAX`] characters.
pub(crate) fn reason_text(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.char_indices().nth(REASON_CHARS_MAX) {
        Some((end, _)) => format!("{}…", &line[..end]),
        None => line,
    }
}

/// A configured host's latest session listing: online, pending, or not answering with why, as
/// the serving box tells, and its reason.
pub(crate) fn host_text(host: &RemoteHostSessions) -> String {
    match &host.listing {
        RemoteHostListing::Running(_) => format!("{} online", host.host),
        RemoteHostListing::Pending => format!("{} pending", host.host),
        RemoteHostListing::Unreachable { reason, cause, .. } => unavailable_text(
            &host.host,
            *cause,
            host.connection.unavailable_since(),
            reason,
        ),
    }
}

/// A host the serving box refused work on, with why it does not answer as far as that box can
/// tell, and the reason its latest attempt failed.
pub(crate) fn host_unavailable_text(unavailable: &RemoteHostUnavailable) -> String {
    unavailable_text(
        unavailable.host(),
        unavailable.cause(),
        unavailable.since(),
        unavailable.reason(),
    )
}

fn unavailable_text(
    host: &RemoteHost,
    cause: RemoteHostUnavailableCause,
    since: Option<RemoteHostTime>,
    reason: &str,
) -> String {
    let since = since.map(|since| {
        time_text(
            AgentTime::from_unix_micros(since.unix_millis() * 1_000),
            now(),
        )
    });
    let at = since
        .as_ref()
        .map_or_default(|since| format!(" at {since}"));
    let state = match cause {
        RemoteHostUnavailableCause::NotAnswering => "not answering".to_owned(),
        RemoteHostUnavailableCause::AsleepOrOff => match &since {
            Some(since) => format!("asleep or off since {since}"),
            None => "asleep or off".to_owned(),
        },
        RemoteHostUnavailableCause::WentToSleep { reason } => match reason {
            mimux_models::RemoteHostSleepReason::Idle => format!("went to sleep{at} (idle)"),
            mimux_models::RemoteHostSleepReason::LidClosed => {
                format!("went to sleep{at} (lid closed)")
            }
            mimux_models::RemoteHostSleepReason::Requested
            | mimux_models::RemoteHostSleepReason::Unknown => format!("went to sleep{at}"),
        },
        RemoteHostUnavailableCause::ShutDown {
            kind: mimux_models::RemoteHostShutdownKind::Reboot,
        } => format!("began restarting{at}"),
        RemoteHostUnavailableCause::ShutDown { .. } => format!("shut down{at}"),
        RemoteHostUnavailableCause::MimuxNotAnswering => "up, Mimux not answering".to_owned(),
        RemoteHostUnavailableCause::NetworkUnreachable => "unreachable over the network".to_owned(),
    };
    format!("{host} {state}: {}", reason_text(reason))
}

pub(crate) fn parse_host(raw: &str) -> Result<RemoteHost, ToolError> {
    RemoteHost::try_new(raw.to_owned())
        .map_err(|_| ToolError::InvalidInput(format!("{raw:?} is not a host name")))
}

pub(crate) fn parse_session(raw: &str) -> Result<SessionName, ToolError> {
    SessionName::try_new(raw.to_owned())
        .map_err(|_| ToolError::InvalidInput(format!("{raw:?} is not a session name")))
}

/// A pane as tmux writes it, such as `%3`.
pub(crate) fn pane_text(pane: TerminalPaneId) -> String {
    format!("%{}", pane.get())
}

/// Reads a pane as tmux writes it, `%3`, as its number alone, or as a herdr-core terminal's
/// address such as `t3`.
pub(crate) fn parse_pane(raw: &str) -> Result<TerminalPaneId, ToolError> {
    let digits = raw.trim_prefix('%');
    digits
        .bytes()
        .all(|byte| byte.is_ascii_digit())
        .then(|| digits.parse().ok())
        .flatten()
        .map(TerminalPaneId::new)
        .or_else(|| TerminalPaneId::from_herdr_core_address(raw))
        .ok_or_else(|| ToolError::InvalidInput(format!("{raw:?} is not a pane such as %3 or t3")))
}

/// A `key=value` token's value: bare unless it holds whitespace or a quote, which would split
/// the line's tokens, and then quoted.
pub(crate) fn token_value(value: &str) -> Cow<'_, str> {
    if value.contains(|character: char| character.is_whitespace() || character == '"') {
        Cow::Owned(format!("{value:?}"))
    } else {
        Cow::Borrowed(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_host_that_does_not_answer_says_why_as_the_serving_box_tells() {
        let host = |cause, since: Option<i64>| RemoteHostSessions {
            host: RemoteHost::try_new("nas".to_owned()).unwrap(),
            listing: RemoteHostListing::Unreachable {
                reason: "ssh: connect to host nas port 22: Connection timed out".to_owned(),
                cause,
                last_known_sessions: Vec::new(),
            },
            connection: mimux_models::RemoteHostConnection::try_new(
                None,
                None,
                since.map(mimux_models::RemoteHostTime::from_unix_millis),
            )
            .unwrap(),
            wake: mimux_models::RemoteHostWake::default(),
            wakeable_hosts: Vec::new(),
        };
        let reason = ": ssh: connect to host nas port 22: Connection timed out";
        assert!(
            host_text(&host(
                RemoteHostUnavailableCause::AsleepOrOff,
                Some(1_700_000_000_000)
            ))
            .starts_with("nas asleep or off since 2023-11-14 22:13 UTC (")
        );
        assert!(
            host_text(&host(
                RemoteHostUnavailableCause::WentToSleep {
                    reason: mimux_models::RemoteHostSleepReason::Idle
                },
                Some(1_700_000_000_000)
            ))
            .starts_with("nas went to sleep at 2023-11-14 22:13 UTC (")
        );
        assert!(
            host_text(&host(
                RemoteHostUnavailableCause::WentToSleep {
                    reason: mimux_models::RemoteHostSleepReason::Idle
                },
                Some(1_700_000_000_000)
            ))
            .contains(" ago) (idle): ")
        );
        for (cause, expected) in [
            (RemoteHostUnavailableCause::AsleepOrOff, "nas asleep or off"),
            (
                RemoteHostUnavailableCause::NotAnswering,
                "nas not answering",
            ),
            (
                RemoteHostUnavailableCause::MimuxNotAnswering,
                "nas up, Mimux not answering",
            ),
            (
                RemoteHostUnavailableCause::NetworkUnreachable,
                "nas unreachable over the network",
            ),
            (
                RemoteHostUnavailableCause::WentToSleep {
                    reason: mimux_models::RemoteHostSleepReason::LidClosed,
                },
                "nas went to sleep (lid closed)",
            ),
            (
                RemoteHostUnavailableCause::ShutDown {
                    kind: mimux_models::RemoteHostShutdownKind::PowerOff,
                },
                "nas shut down",
            ),
            (
                RemoteHostUnavailableCause::ShutDown {
                    kind: mimux_models::RemoteHostShutdownKind::Reboot,
                },
                "nas began restarting",
            ),
        ] {
            assert_eq!(host_text(&host(cause, None)), format!("{expected}{reason}"));
        }
    }

    const MINUTE_MICROS: i64 = 60_000_000;

    #[test]
    fn times_read_in_utc_with_their_distance_from_now() {
        let now = AgentTime::from_unix_micros(1_762_600_000_000_000);
        let later = AgentTime::from_unix_micros(now.unix_micros() + 125 * MINUTE_MICROS);
        let earlier = AgentTime::from_unix_micros(now.unix_micros() - 3 * 24 * 60 * MINUTE_MICROS);

        assert_eq!(time_text(later, now), "2025-11-08 13:11 UTC (in 2h 5m)");
        assert_eq!(time_text(earlier, now), "2025-11-05 11:06 UTC (3d 0h ago)");
        assert_eq!(time_text(now, now), "2025-11-08 11:06 UTC (in 0s)");
    }

    #[test]
    fn panes_read_as_tmux_or_herdr_core_writes_them_or_as_numbers() {
        assert_eq!(parse_pane("%3").ok(), Some(TerminalPaneId::new(3)));
        assert_eq!(parse_pane("12").ok(), Some(TerminalPaneId::new(12)));
        assert_eq!(parse_pane("t1b").ok(), Some(TerminalPaneId::new(20)));
        for invalid in ["", "%", "%x", "-1", "%%3", "+3", "%+3", "%t3", "work"] {
            assert!(parse_pane(invalid).is_err(), "{invalid:?}");
        }
        assert_eq!(pane_text(TerminalPaneId::new(3)), "%3");
    }

    #[test]
    fn token_values_stay_bare_unless_they_would_split_the_line() {
        assert_eq!(token_value("/src/mimux"), "/src/mimux");
        assert_eq!(token_value("/home/ana/my work"), r#""/home/ana/my work""#);
        assert_eq!(token_value("/tmp/a\tb"), r#""/tmp/a\tb""#);
        assert_eq!(token_value("say\"hi"), r#""say\"hi""#);
    }

    #[test]
    fn a_done_agent_that_never_took_a_turn_reads_as_idle() {
        let mut agent = crate::fixtures::agent("c-1", "work", 1, AgentActivity::Done(None));
        assert_eq!(agent_state(&agent), "idle");
        agent.turn_started_at = Some(AgentTime::from_unix_micros(0));
        assert_eq!(agent_state(&agent), "done");
    }

    #[test]
    fn reasons_fold_onto_one_bounded_line() {
        assert_eq!(
            reason_text("ssh: connect\n  refused "),
            "ssh: connect refused"
        );
        let long = "x".repeat(REASON_CHARS_MAX + 5);
        assert_eq!(reason_text(&long).chars().count(), REASON_CHARS_MAX + 1);
    }
}
