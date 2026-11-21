//! The localized text an agent's row shows.

use leptos_i18n::td_string;
use mimux_i18n::Locale;
use mimux_models::agents::{AgentActivity, AgentElapsed, AgentPending, AgentStep, AgentTurnEnding};

pub(super) fn thread_end_text(
    locale: Locale,
    reason: mimux_models::agents::AgentThreadEndReason,
) -> &'static str {
    use mimux_models::agents::AgentThreadEndReason;
    match reason {
        AgentThreadEndReason::SessionEnd => td_string!(locale, agents.thread_end_session),
        AgentThreadEndReason::Clear => td_string!(locale, agents.thread_end_clear),
        AgentThreadEndReason::PaneClosed => td_string!(locale, agents.thread_end_pane),
        AgentThreadEndReason::ShellReturned => td_string!(locale, agents.thread_end_shell),
        AgentThreadEndReason::ProcessGone => td_string!(locale, agents.thread_end_process),
        AgentThreadEndReason::Replaced => td_string!(locale, agents.thread_end_replaced),
    }
}

/// Such as `4m` or `1h 05m`.
pub(crate) fn elapsed_text(locale: Locale, elapsed: AgentElapsed) -> String {
    match elapsed {
        AgentElapsed::UnderMinute => td_string!(locale, agents.elapsed_under_minute).to_owned(),
        AgentElapsed::Minutes(minutes) => {
            td_string!(locale, agents.elapsed_minutes, minutes = minutes)
        }
        AgentElapsed::Hours { hours, minutes } => {
            let minutes = format!("{minutes:02}");
            td_string!(
                locale,
                agents.elapsed_hours,
                hours = hours,
                minutes = minutes
            )
        }
        AgentElapsed::Days { days, hours } => {
            td_string!(locale, agents.elapsed_days, days = days, hours = hours)
        }
    }
}

/// How long the agent has run its turn, waited, or been done, such as `waiting 4m`.
pub(super) fn since_text(
    locale: Locale,
    activity: &AgentActivity,
    elapsed: AgentElapsed,
) -> String {
    let elapsed = elapsed_text(locale, elapsed);
    match activity {
        AgentActivity::Waiting(_) => td_string!(locale, agents.waiting_for, elapsed = elapsed),
        AgentActivity::Done(Some(AgentTurnEnding::Aborted)) => {
            td_string!(locale, agents.stopped_ago, elapsed = elapsed)
        }
        AgentActivity::Done(_) => td_string!(locale, agents.done_ago, elapsed = elapsed),
        AgentActivity::Working | AgentActivity::Errored(_) => elapsed,
    }
}

/// What an agent that needs its owner asks, such as `Wants permission`.
pub(super) fn request_kind_text(locale: Locale, activity: &AgentActivity) -> Option<&'static str> {
    Some(match activity {
        AgentActivity::Waiting(AgentPending::Permission(_)) => {
            td_string!(locale, agents.state_permission)
        }
        AgentActivity::Waiting(AgentPending::Questions(_)) => {
            td_string!(locale, agents.state_question)
        }
        AgentActivity::Waiting(AgentPending::Input(_)) => td_string!(locale, agents.state_input),
        AgentActivity::Errored(_) => td_string!(locale, agents.state_errored),
        AgentActivity::Working | AgentActivity::Done(_) => return None,
    })
}

/// A tool call as one line, such as `Bash just test`.
pub(super) fn step_text(step: &AgentStep) -> String {
    if let Some(line) = step.code_mode_line() {
        return line;
    }
    match &step.summary {
        Some(summary) => format!("{} {summary}", step.tool),
        None => step.tool.to_string(),
    }
}

/// The pending call, question, message, or error of an agent that needs its owner.
pub(super) fn request_text(activity: &AgentActivity) -> Option<String> {
    match activity {
        AgentActivity::Waiting(AgentPending::Permission(step)) => Some(step_text(step)),
        AgentActivity::Waiting(AgentPending::Questions(questions)) => questions
            .as_slice()
            .first()
            .map(|question| question.text().to_string()),
        AgentActivity::Waiting(AgentPending::Input(message)) => Some(message.to_string()),
        AgentActivity::Errored(failure) => Some(match &failure.message {
            Some(message) => format!("{message} ({})", failure.kind),
            None => failure.kind.to_string(),
        }),
        AgentActivity::Working | AgentActivity::Done(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elapsed_time_pads_minutes_after_hours() {
        assert_eq!(elapsed_text(Locale::en, AgentElapsed::UnderMinute), "<1m");
        assert_eq!(
            elapsed_text(
                Locale::en,
                AgentElapsed::Hours {
                    hours: 1,
                    minutes: 5
                }
            ),
            "1h 05m"
        );
    }

    #[test]
    fn waiting_and_done_agents_say_how_their_time_counts() {
        let elapsed = AgentElapsed::Minutes(4);
        assert_eq!(
            since_text(Locale::en, &AgentActivity::Done(None), elapsed),
            "4m ago"
        );
        assert_eq!(
            since_text(
                Locale::en,
                &AgentActivity::Done(Some(AgentTurnEnding::Aborted)),
                elapsed
            ),
            "stopped 4m ago"
        );
        assert_eq!(
            since_text(Locale::en, &AgentActivity::Working, elapsed),
            "4m"
        );
    }
}
