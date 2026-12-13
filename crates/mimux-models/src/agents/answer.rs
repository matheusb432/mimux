//! Answers to a waiting or failed agent, as the input its terminal dialog reads.

use std::{fmt, str::FromStr};

use percent_encoding::{AsciiSet, CONTROLS, percent_decode_str, utf8_percent_encode};
use thiserror::Error;

use super::{
    AGENT_QUESTIONS_MAX, AgentActivity, AgentActivityRevision, AgentDialogScreen, AgentHarness,
    AgentPending, AgentQuestion, AgentQuestions, AgentRegistry, AgentReportOutcome, AgentThreadKey,
    AgentTime, AgentTurnEnding,
};
use crate::terminal_activity::TerminalPaneId;

/// Bounds a free answer, as Claude Code's dialog field holds it.
pub const AGENT_FREE_ANSWER_CHARS_MAX: usize = 4000;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AgentAnswer {
    AllowOnce,
    Deny,
    /// Chooses an option, counted from zero, of a call's only single-select question.
    Option(u8),
    /// Answers every question of a call, in order.
    Questions(AgentQuestionAnswers),
    /// Asks a failed turn to continue.
    Retry,
}

impl AgentAnswer {
    /// Whether the answer is typed into Claude Code's question dialog, which stays open, holding
    /// the typed answer, until Claude Code reports the question call finished.
    #[must_use]
    pub const fn types_into_question_dialog(&self) -> bool {
        matches!(self, Self::Option(_) | Self::Questions(_))
    }

    /// Whether the answer is typed into a permission or question dialog, rather than after a
    /// failed turn.
    #[must_use]
    pub const fn answers_dialog(&self) -> bool {
        !matches!(self, Self::Retry)
    }
}

/// Text typed as a question's own answer: trimmed, on one line, at most
/// [`AGENT_FREE_ANSWER_CHARS_MAX`] characters.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct AgentFreeAnswer(String);

impl AgentFreeAnswer {
    pub fn try_new(value: String) -> Result<Self, AgentFreeAnswerError> {
        let is_answer = !value.is_empty()
            && value.trim() == value
            && !value.chars().any(char::is_control)
            && value.chars().count() <= AGENT_FREE_ANSWER_CHARS_MAX;
        if is_answer {
            Ok(Self(value))
        } else {
            Err(AgentFreeAnswerError)
        }
    }
}

impl AsRef<str> for AgentFreeAnswer {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
#[error("free answers are 1 to 4000 characters on one line without surrounding spaces")]
pub struct AgentFreeAnswerError;

/// One question's answer: the options chosen, counted from zero, and an answer of its own.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentQuestionAnswer {
    options: Vec<u8>,
    free: Option<AgentFreeAnswer>,
}

impl AgentQuestionAnswer {
    /// Options are distinct; something is chosen.
    pub fn try_new(
        options: Vec<u8>,
        free: Option<AgentFreeAnswer>,
    ) -> Result<Self, AgentQuestionAnswerError> {
        if options.is_empty() && free.is_none() {
            return Err(AgentQuestionAnswerError::Empty);
        }
        if options
            .iter()
            .enumerate()
            .any(|(index, option)| options[..index].contains(option))
        {
            return Err(AgentQuestionAnswerError::Repeated);
        }
        Ok(Self { options, free })
    }

    #[must_use]
    pub fn options(&self) -> &[u8] {
        &self.options
    }

    #[must_use]
    pub const fn free(&self) -> Option<&AgentFreeAnswer> {
        self.free.as_ref()
    }

    /// Whether the answer fits the question: one choice for a single-select question, offered
    /// options only, and an answer of its own only where the dialog has a field for it.
    fn fits(&self, question: &AgentQuestion) -> bool {
        let offered = self
            .options
            .iter()
            .all(|option| usize::from(*option) < question.options().len());
        let choices = self.options.len() + usize::from(self.free.is_some());
        let free_field = self.free.is_none() || !question.shows_previews();
        offered && free_field && (question.multi_select() || choices == 1)
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub enum AgentQuestionAnswerError {
    #[error("an answer chooses an option or answers in its own words")]
    Empty,
    #[error("an answer chooses each option once")]
    Repeated,
    #[error("a call's answers answer 1 to {AGENT_QUESTIONS_MAX} questions")]
    Count,
}

/// Answers to each question of one call, in order.
///
/// Their text form, which `mimux agents answer --questions` reads, separates questions with `;`,
/// lists each question's options counted from zero with `,`, and ends with `:` and the free
/// answer percent-encoded, such as `1;0,2:Peas%2C%20early`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentQuestionAnswers(Vec<AgentQuestionAnswer>);

const QUESTION_SEPARATOR: char = ';';
const OPTION_SEPARATOR: char = ',';
const FREE_ANSWER_SEPARATOR: char = ':';
const FREE_ANSWER_ESCAPED: &AsciiSet = &CONTROLS
    .add(b'%')
    .add(b' ')
    .add(QUESTION_SEPARATOR as u8)
    .add(OPTION_SEPARATOR as u8)
    .add(FREE_ANSWER_SEPARATOR as u8);

impl fmt::Display for AgentQuestionAnswers {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, answer) in self.0.iter().enumerate() {
            if index > 0 {
                write!(formatter, "{QUESTION_SEPARATOR}")?;
            }
            let options: Vec<_> = answer.options.iter().map(u8::to_string).collect();
            write!(formatter, "{}", options.join(&OPTION_SEPARATOR.to_string()))?;
            if let Some(free) = &answer.free {
                let encoded = utf8_percent_encode(free.as_ref(), FREE_ANSWER_ESCAPED);
                write!(formatter, "{FREE_ANSWER_SEPARATOR}{encoded}")?;
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub enum AgentQuestionAnswersParseError {
    #[error("options are numbers from 0 through 255 separated by commas")]
    Option,
    #[error("a free answer is percent-encoded UTF-8 text")]
    Encoding,
    #[error(transparent)]
    Free(#[from] AgentFreeAnswerError),
    #[error(transparent)]
    Answer(#[from] AgentQuestionAnswerError),
}

impl FromStr for AgentQuestionAnswers {
    type Err = AgentQuestionAnswersParseError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let answers = text
            .split(QUESTION_SEPARATOR)
            .map(parse_question_answer)
            .collect::<Result<_, _>>()?;
        Ok(Self::try_new(answers)?)
    }
}

fn parse_question_answer(
    text: &str,
) -> Result<AgentQuestionAnswer, AgentQuestionAnswersParseError> {
    let (options, free) = match text.split_once(FREE_ANSWER_SEPARATOR) {
        Some((options, free)) => (options, Some(free)),
        None => (text, None),
    };
    let options = if options.is_empty() {
        Vec::new()
    } else {
        options
            .split(OPTION_SEPARATOR)
            .map(str::parse)
            .collect::<Result<_, _>>()
            .map_err(|_| AgentQuestionAnswersParseError::Option)?
    };
    let free = free.map(parse_free_answer).transpose()?;
    Ok(AgentQuestionAnswer::try_new(options, free)?)
}

fn parse_free_answer(text: &str) -> Result<AgentFreeAnswer, AgentQuestionAnswersParseError> {
    let decoded = percent_decode_str(text)
        .decode_utf8()
        .map_err(|_| AgentQuestionAnswersParseError::Encoding)?;
    Ok(AgentFreeAnswer::try_new(decoded.into_owned())?)
}

impl AgentQuestionAnswers {
    pub fn try_new(answers: Vec<AgentQuestionAnswer>) -> Result<Self, AgentQuestionAnswerError> {
        if answers.is_empty() || answers.len() > AGENT_QUESTIONS_MAX {
            return Err(AgentQuestionAnswerError::Count);
        }
        Ok(Self(answers))
    }

    #[must_use]
    pub fn as_slice(&self) -> &[AgentQuestionAnswer] {
        &self.0
    }
}

/// Keys Claude Code's terminal reads.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AgentInput {
    /// A digit from 1 through 9, which chooses that dialog option at once.
    Digit(u8),
    /// Rejects a permission request and ends the turn.
    Escape,
    /// Text submitted with Enter.
    Line(&'static str),
    /// Keys the dialog reads one at a time.
    Keystrokes(Vec<AgentKeystroke>),
}

/// One key of a question dialog.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AgentKeystroke {
    /// Chooses or toggles the option of that number.
    Digit(u8),
    Down,
    Enter,
    /// Typed into the dialog's own-answer field.
    Text(AgentFreeAnswer),
}

#[derive(Clone, Debug, Eq, PartialEq)]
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
    /// Typing again could choose wrong options in a dialog an earlier answer half answered.
    #[error("an answer was already typed into the agent's question dialog, which is still open")]
    Typed,
    #[error(
        "the agent's terminal shows another dialog than the one answered, so nothing was typed"
    )]
    NotShown,
}

const RETRY_LINE: &str = "continue";
/// The review tab's first choice, which submits a call's answers.
const SUBMIT_DIGIT: u8 = 1;

/// The keys that answer `questions` as Claude Code 2.1's dialog reads them. Each question opens
/// on its first option; its own-answer field follows the options, and a multi-select question's
/// Submit item follows that. A single-select choice moves to the next question, but a question
/// showing previews only moves to the option its digit names and takes Enter to choose it. A
/// review tab follows the last question, except for a call of one single-select question.
fn question_keystrokes(
    questions: &AgentQuestions,
    answers: &AgentQuestionAnswers,
) -> Result<AgentInput, AgentAnswerError> {
    let pairs = questions.as_slice().iter().zip(answers.as_slice());
    if questions.as_slice().len() != answers.as_slice().len()
        || pairs
            .clone()
            .any(|(question, answer)| !answer.fits(question))
    {
        return Err(AgentAnswerError::Mismatched);
    }
    let digit = |option: u8| AgentKeystroke::Digit(option + 1);
    let mut keys = Vec::new();
    for (question, answer) in pairs {
        let downs_to_free_field = question.options().len();
        keys.extend(answer.options().iter().copied().map(digit));
        if question.shows_previews() {
            keys.push(AgentKeystroke::Enter);
        } else if let Some(free) = answer.free() {
            keys.extend(std::iter::repeat_n(
                AgentKeystroke::Down,
                downs_to_free_field,
            ));
            keys.push(AgentKeystroke::Text(free.clone()));
            keys.push(if question.multi_select() {
                AgentKeystroke::Down
            } else {
                AgentKeystroke::Enter
            });
        } else if question.multi_select() {
            keys.extend(std::iter::repeat_n(
                AgentKeystroke::Down,
                downs_to_free_field + 1,
            ));
        }
        if question.multi_select() {
            keys.push(AgentKeystroke::Enter);
        }
    }
    if questions.single_choice().is_none() {
        keys.push(AgentKeystroke::Digit(SUBMIT_DIGIT));
    }
    Ok(AgentInput::Keystrokes(keys))
}

impl AgentRegistry {
    /// The input that gives `answer` to the agent, if it still shows the activity `revision`
    /// names and the answer fits it.
    pub fn answer_input(
        &self,
        thread: &AgentThreadKey,
        revision: AgentActivityRevision,
        answer: &AgentAnswer,
    ) -> Result<AgentInputTarget, AgentAnswerError> {
        let record = self
            .agents
            .get(thread)
            .ok_or(AgentAnswerError::UnknownAgent)?;
        if record.revision() != revision {
            return Err(AgentAnswerError::Stale);
        }
        if record.typed_answer().is_some() {
            return Err(AgentAnswerError::Typed);
        }
        // The keys below answer Claude Code's dialogs, not Codex's.
        if thread.harness == AgentHarness::Codex {
            return Err(AgentAnswerError::Mismatched);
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
                let question = questions
                    .single_choice()
                    .ok_or(AgentAnswerError::Mismatched)?;
                if usize::from(*index) >= question.options().len() {
                    return Err(AgentAnswerError::Mismatched);
                }
                if question.shows_previews() {
                    AgentInput::Keystrokes(vec![
                        AgentKeystroke::Digit(index + 1),
                        AgentKeystroke::Enter,
                    ])
                } else {
                    AgentInput::Digit(index + 1)
                }
            }
            (
                AgentActivity::Waiting(AgentPending::Questions(questions)),
                AgentAnswer::Questions(answers),
            ) => question_keystrokes(questions, answers)?,
            (AgentActivity::Errored(_), AgentAnswer::Retry) => AgentInput::Line(RETRY_LINE),
            _ => return Err(AgentAnswerError::Mismatched),
        };
        Ok(AgentInputTarget {
            pane: record.pane,
            input,
        })
    }

    /// Checks that the agent's terminal shows the dialog of the activity `revision` names before
    /// an answer is typed into it. When it shows another request the agent queued, the agent
    /// waits on that one instead, at a new revision.
    pub fn confirm_dialog_shown(
        &mut self,
        thread: &AgentThreadKey,
        revision: AgentActivityRevision,
        screen: &AgentDialogScreen,
        at: AgentTime,
    ) -> Result<(), AgentAnswerError> {
        let record = self
            .agents
            .get(thread)
            .ok_or(AgentAnswerError::UnknownAgent)?;
        if record.revision() != revision {
            return Err(AgentAnswerError::Stale);
        }
        if let AgentActivity::Waiting(pending) = &record.activity
            && !screen.shows(pending)
        {
            self.tracking(thread, |registry| {
                registry
                    .agents
                    .get_mut(thread)
                    .map(|record| record.wait_on_screen(screen, at))
            });
            return Err(AgentAnswerError::NotShown);
        }
        Ok(())
    }

    /// Shows an answered agent working, waiting on the question dialog queued behind the
    /// answered request, or done after a deny, until its next report, unless a report moved it
    /// past the revision the answer was for. An agent whose turn had ended
    /// before a background subagent asked returns to how its turn ended. An answer typed into a
    /// question dialog leaves the agent waiting with the answer typed, until Claude Code reports
    /// the dialog's call finished.
    pub fn record_answer(
        &mut self,
        thread: &AgentThreadKey,
        revision: AgentActivityRevision,
        answer: &AgentAnswer,
        at: AgentTime,
    ) -> AgentReportOutcome {
        self.tracking(thread, |registry| {
            registry.record_tracked_answer(thread, revision, answer, at)
        })
    }

    fn record_tracked_answer(
        &mut self,
        thread: &AgentThreadKey,
        revision: AgentActivityRevision,
        answer: &AgentAnswer,
        at: AgentTime,
    ) -> AgentReportOutcome {
        let Some(record) = self
            .agents
            .get_mut(thread)
            .filter(|record| record.revision() == revision)
        else {
            return AgentReportOutcome::Ignored;
        };
        let (changed, _) = match answer {
            _ if answer.types_into_question_dialog() => (record.type_answer(at), false),
            // A background subagent's denied call leaves its done parent done.
            AgentAnswer::Deny if record.waits_after_turn() => record.leave_wait(at),
            AgentAnswer::Deny => {
                record.end_turn(AgentActivity::Done(Some(AgentTurnEnding::Aborted)), at)
            }
            AgentAnswer::AllowOnce
            | AgentAnswer::Option(_)
            | AgentAnswer::Questions(_)
            | AgentAnswer::Retry => record.leave_wait(at),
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
        AgentConversationId, AgentEvent, AgentFailure, AgentQuestion, AgentQuestions, AgentReport,
        AgentStep, AgentTaskIds, AgentText, AgentToolName, AgentToolUseId, AgentTypedAnswer,
    };

    fn thread_in(harness: AgentHarness) -> AgentThreadKey {
        AgentThreadKey {
            harness,
            conversation: AgentConversationId::try_new("main".to_owned()).unwrap(),
        }
    }

    fn thread() -> AgentThreadKey {
        thread_in(AgentHarness::ClaudeCode)
    }

    fn text(raw: &str) -> AgentText {
        AgentText::from_text(raw).unwrap()
    }

    fn registry_after(events: Vec<AgentEvent>) -> AgentRegistry {
        registry_in(AgentHarness::ClaudeCode, events)
    }

    fn registry_in(harness: AgentHarness, events: Vec<AgentEvent>) -> AgentRegistry {
        let mut registry = AgentRegistry::default();
        for (at, event) in (1..).zip(events) {
            registry.apply(AgentReport {
                thread: thread_in(harness),
                pane: TerminalPaneId::new(7),
                observed_at: AgentTime::from_unix_micros(at),
                tasks: AgentTaskIds::default(),
                claude_home: None,
                working_directory: None,
                event,
            });
        }
        registry
    }

    #[test]
    fn a_codex_agent_takes_no_answer_typed_for_claude_code() {
        let registry = registry_in(
            AgentHarness::Codex,
            vec![
                AgentEvent::PromptSubmitted,
                AgentEvent::PermissionRequested(AgentStep {
                    tool: AgentToolName::from_text("Bash").unwrap(),
                    summary: None,
                }),
            ],
        );

        assert_eq!(
            registry
                .answer_input(
                    &thread_in(AgentHarness::Codex),
                    revision(&registry),
                    &AgentAnswer::AllowOnce
                )
                .map(|target| target.input),
            Err(AgentAnswerError::Mismatched)
        );
    }

    fn revision(registry: &AgentRegistry) -> AgentActivityRevision {
        let mut records = registry.agents.values();
        records.next().unwrap().revision()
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
                .answer_input(&thread(), current, &answer)
                .map(|target| target.input)
        };
        assert_eq!(input(AgentAnswer::AllowOnce), Ok(AgentInput::Digit(1)));
        assert_eq!(input(AgentAnswer::Deny), Ok(AgentInput::Escape));
        assert_eq!(input(AgentAnswer::Retry), Err(AgentAnswerError::Mismatched));
        assert_eq!(
            registry.answer_input(
                &thread(),
                AgentActivityRevision::new(current.get() - 1),
                &AgentAnswer::AllowOnce
            ),
            Err(AgentAnswerError::Stale)
        );
        assert_eq!(
            registry.record_answer(
                &thread(),
                AgentActivityRevision::new(current.get() + 1),
                &AgentAnswer::Deny,
                AgentTime::from_unix_micros(9)
            ),
            AgentReportOutcome::Ignored
        );
        assert_eq!(
            registry.record_answer(
                &thread(),
                current,
                &AgentAnswer::Deny,
                AgentTime::from_unix_micros(9)
            ),
            AgentReportOutcome::Changed
        );
        assert_eq!(
            registry.agents[&thread()].activity,
            AgentActivity::Done(Some(AgentTurnEnding::Aborted))
        );
    }

    #[test]
    fn only_a_single_choice_question_takes_an_option() {
        let single = registry_after(vec![AgentEvent::PromptSubmitted, question(false, 1)]);
        let answer = |registry: &AgentRegistry, index| {
            registry
                .answer_input(&thread(), revision(registry), &AgentAnswer::Option(index))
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
                .answer_input(&thread(), revision(&registry), &AgentAnswer::Retry)
                .map(|target| target.input),
            Ok(AgentInput::Line("continue"))
        );
        // The same conversation in another harness is another thread.
        let unknown = thread_in(AgentHarness::Codex);
        assert_eq!(
            registry.answer_input(&unknown, revision(&registry), &AgentAnswer::Retry),
            Err(AgentAnswerError::UnknownAgent)
        );
    }

    fn asked(shapes: &[(bool, usize)]) -> AgentRegistry {
        let shapes: Vec<_> = shapes
            .iter()
            .map(|&(multi_select, options)| (multi_select, options, false))
            .collect();
        asked_with_previews(&shapes)
    }

    /// Asks questions of `(multi_select, options, option_previews)`.
    fn asked_with_previews(shapes: &[(bool, usize, bool)]) -> AgentRegistry {
        let questions = shapes
            .iter()
            .map(|&(multi_select, options, option_previews)| {
                let question = AgentQuestion::try_new(
                    None,
                    text("Which?"),
                    multi_select,
                    (0..options)
                        .map(|index| text(&format!("O{index}")))
                        .collect(),
                )
                .unwrap();
                if option_previews {
                    question.with_option_previews()
                } else {
                    question
                }
            })
            .collect();
        registry_after(vec![
            AgentEvent::PromptSubmitted,
            AgentEvent::QuestionsAsked {
                questions: AgentQuestions::try_new(questions).unwrap(),
                tool_use: None,
            },
        ])
    }

    fn answers(answers: &[(&[u8], Option<&str>)]) -> AgentAnswer {
        AgentAnswer::Questions(
            AgentQuestionAnswers::try_new(
                answers
                    .iter()
                    .map(|(options, free)| {
                        AgentQuestionAnswer::try_new(
                            options.to_vec(),
                            free.map(|free| AgentFreeAnswer::try_new(free.to_owned()).unwrap()),
                        )
                        .unwrap()
                    })
                    .collect(),
            )
            .unwrap(),
        )
    }

    fn keystrokes(
        registry: &AgentRegistry,
        answer: &AgentAnswer,
    ) -> Result<AgentInput, AgentAnswerError> {
        registry
            .answer_input(&thread(), revision(registry), answer)
            .map(|target| target.input)
    }

    /// The sequences Claude Code 2.1.312's dialog took in a disposable session.
    #[test]
    fn whole_calls_type_the_keys_their_dialog_reads() {
        use AgentKeystroke::{Digit, Down, Enter};
        let free =
            |raw: &str| AgentKeystroke::Text(AgentFreeAnswer::try_new(raw.to_owned()).unwrap());
        assert_eq!(
            keystrokes(
                &asked(&[(false, 3), (true, 3)]),
                &answers(&[(&[1], None), (&[0, 2], Some("Peas"))])
            ),
            Ok(AgentInput::Keystrokes(vec![
                Digit(2),
                Digit(1),
                Digit(3),
                Down,
                Down,
                Down,
                free("Peas"),
                Down,
                Enter,
                Digit(1),
            ]))
        );
        assert_eq!(
            keystrokes(
                &asked(&[(false, 2), (true, 2)]),
                &answers(&[(&[], Some("Fork")), (&[], Some("Mites"))])
            ),
            Ok(AgentInput::Keystrokes(vec![
                Down,
                Down,
                free("Fork"),
                Enter,
                Down,
                Down,
                free("Mites"),
                Down,
                Enter,
                Digit(1),
            ]))
        );
        assert_eq!(
            keystrokes(&asked(&[(true, 3)]), &answers(&[(&[1], None)])),
            Ok(AgentInput::Keystrokes(vec![
                Digit(2),
                Down,
                Down,
                Down,
                Down,
                Enter,
                Digit(1),
            ]))
        );
        assert_eq!(
            keystrokes(&asked(&[(false, 2)]), &answers(&[(&[], Some("Clover"))])),
            Ok(AgentInput::Keystrokes(vec![
                Down,
                Down,
                free("Clover"),
                Enter
            ]))
        );
    }

    /// The sequences Claude Code 2.1.328's dialog took in a disposable session, where a
    /// single-select question whose options carry previews showed them beside its options.
    #[test]
    fn questions_showing_previews_take_enter_after_their_digit() {
        use AgentKeystroke::{Digit, Down, Enter};
        assert_eq!(
            keystrokes(
                &asked_with_previews(&[
                    (false, 3, false),
                    (false, 3, true),
                    (true, 3, false),
                    (false, 2, true)
                ]),
                &answers(&[(&[1], None), (&[1], None), (&[0, 2], None), (&[1], None)])
            ),
            Ok(AgentInput::Keystrokes(vec![
                Digit(2),
                Digit(2),
                Enter,
                Digit(1),
                Digit(3),
                Down,
                Down,
                Down,
                Down,
                Enter,
                Digit(2),
                Enter,
                Digit(1),
            ]))
        );
        assert_eq!(
            keystrokes(
                &asked_with_previews(&[(true, 2, true), (false, 2, false)]),
                &answers(&[(&[1], None), (&[0], None)])
            ),
            Ok(AgentInput::Keystrokes(vec![
                Digit(2),
                Down,
                Down,
                Down,
                Enter,
                Digit(1),
                Digit(1),
            ])),
            "a multi-select question shows no previews"
        );
        let lone = asked_with_previews(&[(false, 3, true)]);
        assert_eq!(
            keystrokes(&lone, &answers(&[(&[2], None)])),
            Ok(AgentInput::Keystrokes(vec![Digit(3), Enter]))
        );
        assert_eq!(
            lone.answer_input(&thread(), revision(&lone), &AgentAnswer::Option(2))
                .map(|target| target.input),
            Ok(AgentInput::Keystrokes(vec![Digit(3), Enter]))
        );
        assert_eq!(
            keystrokes(&lone, &answers(&[(&[], Some("Moss"))])),
            Err(AgentAnswerError::Mismatched),
            "a dialog showing previews has no own-answer field"
        );
    }

    #[test]
    fn a_typed_question_answer_waits_for_its_call_to_finish_and_refuses_another() {
        let tool_use = AgentToolUseId::try_new("toolu_q".to_owned()).unwrap();
        for (question_count, answer) in [
            (1, AgentAnswer::Option(0)),
            (2, answers(&[(&[0], None), (&[0], None)])),
        ] {
            let mut registry = registry_after(vec![
                AgentEvent::PromptSubmitted,
                AgentEvent::QuestionsAsked {
                    questions: AgentQuestions::try_new(vec![
                        AgentQuestion::try_new(
                            None,
                            text("Which?"),
                            false,
                            vec![text("A")]
                        )
                        .unwrap();
                        question_count
                    ])
                    .unwrap(),
                    tool_use: Some(tool_use.clone()),
                },
            ]);
            let asked = revision(&registry);
            let typed_at = AgentTime::from_unix_micros(9);

            assert_eq!(
                registry.record_answer(&thread(), asked, &answer, typed_at),
                AgentReportOutcome::Changed,
                "{answer:?}"
            );
            assert!(matches!(
                registry.agents[&thread()].activity,
                AgentActivity::Waiting(_)
            ));
            assert_eq!(revision(&registry), asked);
            assert_eq!(
                registry.agents[&thread()].typed_answer(),
                Some(AgentTypedAnswer::new(typed_at))
            );
            assert_eq!(
                registry.answer_input(&thread(), asked, &answer),
                Err(AgentAnswerError::Typed)
            );

            registry.apply(AgentReport {
                thread: thread(),
                pane: TerminalPaneId::new(7),
                observed_at: AgentTime::from_unix_micros(10),
                tasks: AgentTaskIds::default(),
                claude_home: None,
                working_directory: None,
                event: AgentEvent::ToolFinished {
                    tool_use: Some(tool_use.clone()),
                    interrupted: false,
                    subagent: None,
                },
            });
            assert_eq!(registry.agents[&thread()].activity, AgentActivity::Working);
            assert_eq!(registry.agents[&thread()].typed_answer(), None);
        }
    }

    #[test]
    fn whole_call_answers_fit_each_question() {
        let registry = asked(&[(false, 2), (true, 2)]);
        for mismatched in [
            answers(&[(&[0], None)]),
            answers(&[(&[0, 1], None), (&[0], None)]),
            answers(&[(&[0], Some("Both")), (&[0], None)]),
            answers(&[(&[0], None), (&[2], None)]),
        ] {
            assert_eq!(
                keystrokes(&registry, &mismatched),
                Err(AgentAnswerError::Mismatched),
                "{mismatched:?}"
            );
        }
        assert!(
            keystrokes(
                &registry,
                &answers(&[(&[1], None), (&[0, 1], Some("Mites"))])
            )
            .is_ok()
        );
    }

    #[test]
    fn free_answers_and_question_answers_hold_their_bounds() {
        assert!(AgentFreeAnswer::try_new("Peas, early".to_owned()).is_ok());
        for invalid in ["", " Peas", "Peas ", "two\nlines"] {
            assert_eq!(
                AgentFreeAnswer::try_new(invalid.to_owned()),
                Err(AgentFreeAnswerError)
            );
        }
        assert!(AgentFreeAnswer::try_new("é".repeat(AGENT_FREE_ANSWER_CHARS_MAX)).is_ok());
        assert!(AgentFreeAnswer::try_new("a".repeat(AGENT_FREE_ANSWER_CHARS_MAX + 1)).is_err());
        assert_eq!(
            AgentQuestionAnswer::try_new(Vec::new(), None),
            Err(AgentQuestionAnswerError::Empty)
        );
        assert_eq!(
            AgentQuestionAnswer::try_new(vec![1, 1], None),
            Err(AgentQuestionAnswerError::Repeated)
        );
        let one = AgentQuestionAnswer::try_new(vec![0], None).unwrap();
        assert_eq!(
            AgentQuestionAnswers::try_new(Vec::new()),
            Err(AgentQuestionAnswerError::Count)
        );
        assert_eq!(
            AgentQuestionAnswers::try_new(vec![one; AGENT_QUESTIONS_MAX + 1]),
            Err(AgentQuestionAnswerError::Count)
        );
    }

    #[test]
    fn question_answers_read_back_their_text_form() {
        let text = "1;0,2:Peas%2C%20early%3B%3A%25";
        let parsed: AgentQuestionAnswers = text.parse().unwrap();
        assert_eq!(parsed.as_slice()[0].options(), [1]);
        assert_eq!(
            parsed.as_slice()[1].free().map(AsRef::as_ref),
            Some("Peas, early;:%")
        );
        assert_eq!(parsed.to_string(), text);
        assert_eq!(
            ":Clover"
                .parse::<AgentQuestionAnswers>()
                .unwrap()
                .as_slice()[0]
                .free()
                .map(AsRef::as_ref),
            Some("Clover")
        );
        for (invalid, error) in [
            (
                "",
                AgentQuestionAnswersParseError::Answer(AgentQuestionAnswerError::Empty),
            ),
            ("1;x", AgentQuestionAnswersParseError::Option),
            (
                "1,1",
                AgentQuestionAnswersParseError::Answer(AgentQuestionAnswerError::Repeated),
            ),
            (":%FF", AgentQuestionAnswersParseError::Encoding),
            (
                ":%20Peas",
                AgentQuestionAnswersParseError::Free(AgentFreeAnswerError),
            ),
        ] {
            assert_eq!(
                invalid.parse::<AgentQuestionAnswers>(),
                Err(error),
                "{invalid}"
            );
        }
    }
}
