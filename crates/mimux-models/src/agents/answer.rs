//! Answers to a waiting or failed agent, as the input its terminal dialog reads.

use thiserror::Error;

use super::{
    AgentActivity, AgentActivityRevision, AgentConversationId, AgentPending, AgentRegistry,
    AgentReportOutcome, AgentTime,
};
use crate::terminal_activity::TerminalPaneId;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AgentAnswer {
    AllowOnce,
    Deny,
    /// Chooses an option, counted from zero, of a call's only single-select question.
    Option(u8),
    /// Asks a failed turn to continue.
    Retry,
}

/// Keys Claude Code's terminal reads.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AgentInput {
    /// A digit from 1 through 9, which chooses that dialog option at once.
    Digit(u8),
    /// Rejects a permission request and ends the turn.
    Escape,
    /// Text submitted with Enter.
    Line(&'static str),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AgentInputTarget {
    pub pane: TerminalPaneId,
    pub input: AgentInput,
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub enum AgentAnswerError {
    #[error("the agent is not running")]
    UnknownAgent,
    #[error("the agent moved on since it was shown")]
    Stale,
    #[error("the answer does not fit what the agent waits on")]
    Mismatched,
}

const RETRY_LINE: &str = "continue";

impl AgentRegistry {
    /// The input that gives `answer` to the agent, if it still shows the activity `revision`
    /// names and the answer fits it.
    pub fn answer_input(
        &self,
        conversation: &AgentConversationId,
        revision: AgentActivityRevision,
        answer: AgentAnswer,
    ) -> Result<AgentInputTarget, AgentAnswerError> {
        let record = self
            .agents
            .get(conversation)
            .ok_or(AgentAnswerError::UnknownAgent)?;
        if record.revision() != revision {
            return Err(AgentAnswerError::Stale);
        }
        let input = match (&record.activity, answer) {
            (AgentActivity::Waiting(AgentPending::Permission(_)), AgentAnswer::AllowOnce) => {
                AgentInput::Digit(1)
            }
            (AgentActivity::Waiting(AgentPending::Permission(_)), AgentAnswer::Deny) => {
                AgentInput::Escape
            }
            (
                AgentActivity::Waiting(AgentPending::Questions(questions)),
                AgentAnswer::Option(index),
            ) => {
                let options = questions
                    .single_choice()
                    .ok_or(AgentAnswerError::Mismatched)?
                    .options()
                    .len();
                if usize::from(index) >= options {
                    return Err(AgentAnswerError::Mismatched);
                }
                AgentInput::Digit(index + 1)
            }
            (AgentActivity::Errored(_), AgentAnswer::Retry) => AgentInput::Line(RETRY_LINE),
            _ => return Err(AgentAnswerError::Mismatched),
        };
        Ok(AgentInputTarget {
            pane: record.pane,
            input,
        })
    }

    /// Shows an answered agent working, or done after a deny, until its next report, unless
    /// a report moved it past the revision the answer was for.
    pub fn record_answer(
        &mut self,
        conversation: &AgentConversationId,
        revision: AgentActivityRevision,
        answer: AgentAnswer,
        at: AgentTime,
    ) -> AgentReportOutcome {
        let Some(record) = self
            .agents
            .get_mut(conversation)
            .filter(|record| record.revision() == revision)
        else {
            return AgentReportOutcome::Ignored;
        };
        let (changed, _) = match answer {
            AgentAnswer::Deny => record.end_turn(AgentActivity::Done, at),
            AgentAnswer::AllowOnce | AgentAnswer::Option(_) | AgentAnswer::Retry => {
                record.set_activity(AgentActivity::Working, at)
            }
        };
        if changed {
            AgentReportOutcome::Changed
        } else {
            AgentReportOutcome::Unchanged
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::{
        AgentEvent, AgentFailure, AgentQuestion, AgentQuestions, AgentReport, AgentStep,
        AgentTaskIds, AgentText, AgentToolName,
    };

    fn conversation() -> AgentConversationId {
        AgentConversationId::try_new("main".to_owned()).unwrap()
    }

    fn text(raw: &str) -> AgentText {
        AgentText::from_text(raw).unwrap()
    }

    fn registry_after(events: Vec<AgentEvent>) -> AgentRegistry {
        let mut registry = AgentRegistry::default();
        for (at, event) in (1..).zip(events) {
            registry.apply(AgentReport {
                conversation: conversation(),
                pane: TerminalPaneId::new(7),
                observed_at: AgentTime::from_unix_micros(at),
                tasks: AgentTaskIds::default(),
                event,
            });
        }
        registry
    }

    fn revision(registry: &AgentRegistry) -> AgentActivityRevision {
        registry.agents[&conversation()].revision()
    }

    fn question(multi_select: bool, count: usize) -> AgentEvent {
        let question = AgentQuestion::try_new(
            None,
            text("Which?"),
            multi_select,
            vec![text("A"), text("B")],
        )
        .unwrap();
        AgentEvent::QuestionsAsked {
            questions: AgentQuestions::try_new(vec![question; count]).unwrap(),
            tool_use: None,
        }
    }

    #[test]
    fn permissions_take_the_first_option_or_escape() {
        let mut registry = registry_after(vec![
            AgentEvent::PromptSubmitted,
            AgentEvent::PermissionRequested(AgentStep {
                tool: AgentToolName::from_text("Bash").unwrap(),
                summary: AgentText::from_text("just test"),
            }),
        ]);
        let current = revision(&registry);
        let input = |answer| {
            registry
                .answer_input(&conversation(), current, answer)
                .map(|target| target.input)
        };
        assert_eq!(input(AgentAnswer::AllowOnce), Ok(AgentInput::Digit(1)));
        assert_eq!(input(AgentAnswer::Deny), Ok(AgentInput::Escape));
        assert_eq!(input(AgentAnswer::Retry), Err(AgentAnswerError::Mismatched));
        assert_eq!(
            registry.answer_input(
                &conversation(),
                AgentActivityRevision::new(current.get() - 1),
                AgentAnswer::AllowOnce
            ),
            Err(AgentAnswerError::Stale)
        );
        assert_eq!(
            registry.record_answer(
                &conversation(),
                AgentActivityRevision::new(current.get() + 1),
                AgentAnswer::Deny,
                AgentTime::from_unix_micros(9)
            ),
            AgentReportOutcome::Ignored
        );
        assert_eq!(
            registry.record_answer(
                &conversation(),
                current,
                AgentAnswer::Deny,
                AgentTime::from_unix_micros(9)
            ),
            AgentReportOutcome::Changed
        );
        assert_eq!(
            registry.agents[&conversation()].activity,
            AgentActivity::Done
        );
    }

    #[test]
    fn only_a_single_choice_question_takes_an_option() {
        let single = registry_after(vec![AgentEvent::PromptSubmitted, question(false, 1)]);
        let answer = |registry: &AgentRegistry, index| {
            registry
                .answer_input(
                    &conversation(),
                    revision(registry),
                    AgentAnswer::Option(index),
                )
                .map(|target| target.input)
        };
        assert_eq!(answer(&single, 1), Ok(AgentInput::Digit(2)));
        assert_eq!(answer(&single, 2), Err(AgentAnswerError::Mismatched));
        let multi = registry_after(vec![AgentEvent::PromptSubmitted, question(true, 1)]);
        assert_eq!(answer(&multi, 0), Err(AgentAnswerError::Mismatched));
        let several = registry_after(vec![AgentEvent::PromptSubmitted, question(false, 2)]);
        assert_eq!(answer(&several, 0), Err(AgentAnswerError::Mismatched));
    }

    #[test]
    fn a_failed_turn_retries_with_a_line() {
        let registry = registry_after(vec![
            AgentEvent::PromptSubmitted,
            AgentEvent::TurnFailed(AgentFailure {
                kind: text("overloaded"),
                message: None,
            }),
        ]);
        assert_eq!(
            registry
                .answer_input(&conversation(), revision(&registry), AgentAnswer::Retry)
                .map(|target| target.input),
            Ok(AgentInput::Line("continue"))
        );
        let unknown = AgentConversationId::try_new("other".to_owned()).unwrap();
        assert_eq!(
            registry.answer_input(&unknown, revision(&registry), AgentAnswer::Retry),
            Err(AgentAnswerError::UnknownAgent)
        );
    }
}
