//! Questions an agent asks its owner in the final message of a turn, outside its harness's
//! question dialog, as a cheap model detects them.

use thiserror::Error;

use super::{AGENT_QUESTION_OPTIONS_MAX, AgentText};

/// Characters of a turn's final message that reach the detector; a longer message keeps its end,
/// where agents ask what they ask.
pub const AGENT_TURN_MESSAGE_CHARS_MAX: usize = 16_000;
/// Questions one turn's detection keeps.
pub const AGENT_TURN_QUESTIONS_MAX: usize = 8;
/// What marks the start of a message that lost its beginning.
const TURN_MESSAGE_TRUNCATION_PREFIX: char = '\u{2026}';

/// The final message of a turn, with its line breaks, as the harness's `Stop` hook hands it:
/// printable, trimmed, and at most [`AGENT_TURN_MESSAGE_CHARS_MAX`] characters, keeping the end.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct AgentTurnMessage(String);

impl AgentTurnMessage {
    /// Replaces control characters but line breaks and tabs with spaces, trims the text, and keeps
    /// its last characters, starting a shortened message with an ellipsis. Returns `None` when
    /// nothing printable remains.
    #[must_use]
    pub fn from_text(raw: &str) -> Option<Self> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return None;
        }
        let characters_count = trimmed.chars().count();
        let mut text = String::with_capacity(trimmed.len().min(AGENT_TURN_MESSAGE_CHARS_MAX * 4));
        let kept = if characters_count > AGENT_TURN_MESSAGE_CHARS_MAX {
            text.push(TURN_MESSAGE_TRUNCATION_PREFIX);
            AGENT_TURN_MESSAGE_CHARS_MAX - 1
        } else {
            characters_count
        };
        text.extend(trimmed.chars().skip(characters_count - kept).map(
            |character| match character {
                '\n' | '\t' => character,
                _ if character.is_control() => ' ',
                _ => character,
            },
        ));
        Some(Self(text))
    }

    /// Accepts only text that [`Self::from_text`] would keep unchanged.
    pub fn try_new(value: String) -> Result<Self, AgentTurnMessageError> {
        if Self::from_text(&value).is_some_and(|message| message.0 == value) {
            return Ok(Self(value));
        }
        Err(AgentTurnMessageError)
    }
}

impl AsRef<str> for AgentTurnMessage {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
#[error("a turn's message is empty, unprintable, or too long")]
pub struct AgentTurnMessageError;

/// The options a choice offers, 2 to [`AGENT_QUESTION_OPTIONS_MAX`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentTurnQuestionOptions(Vec<AgentText>);

impl AgentTurnQuestionOptions {
    pub fn try_new(options: Vec<AgentText>) -> Result<Self, AgentTurnQuestionsError> {
        if !(2..=AGENT_QUESTION_OPTIONS_MAX).contains(&options.len()) {
            return Err(AgentTurnQuestionsError::OptionCount);
        }
        Ok(Self(options))
    }

    #[must_use]
    pub fn as_slice(&self) -> &[AgentText] {
        &self.0
    }
}

/// One question a turn's final message asks the owner.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AgentTurnQuestion {
    /// Asks the owner to approve a next step the agent proposes, such as "Should I start on step
    /// 1?".
    Confirmation(AgentText),
    /// Asks the owner to pick among options the message lists.
    Choice {
        text: AgentText,
        options: AgentTurnQuestionOptions,
    },
    /// Asks for a decision, preference, or fact the owner answers in their own words.
    Open(AgentText),
}

impl AgentTurnQuestion {
    #[must_use]
    pub const fn text(&self) -> &AgentText {
        match self {
            Self::Confirmation(text) | Self::Open(text) | Self::Choice { text, .. } => text,
        }
    }

    /// The options of a choice; none for other questions.
    #[must_use]
    pub fn options(&self) -> &[AgentText] {
        match self {
            Self::Choice { options, .. } => options.as_slice(),
            Self::Confirmation(_) | Self::Open(_) => &[],
        }
    }
}

/// The questions one turn's final message asks, 1 to [`AGENT_TURN_QUESTIONS_MAX`], in the order
/// the message asks them.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentTurnQuestions(Vec<AgentTurnQuestion>);

impl AgentTurnQuestions {
    pub fn try_new(questions: Vec<AgentTurnQuestion>) -> Result<Self, AgentTurnQuestionsError> {
        if questions.is_empty() || questions.len() > AGENT_TURN_QUESTIONS_MAX {
            return Err(AgentTurnQuestionsError::QuestionCount);
        }
        Ok(Self(questions))
    }

    /// Keeps the first [`AGENT_TURN_QUESTIONS_MAX`] questions; `None` when there are none.
    #[must_use]
    pub fn from_detected(mut questions: Vec<AgentTurnQuestion>) -> Option<Self> {
        questions.truncate(AGENT_TURN_QUESTIONS_MAX);
        (!questions.is_empty()).then_some(Self(questions))
    }

    #[must_use]
    pub fn as_slice(&self) -> &[AgentTurnQuestion] {
        &self.0
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub enum AgentTurnQuestionsError {
    #[error("a turn asks 1 to {AGENT_TURN_QUESTIONS_MAX} questions")]
    QuestionCount,
    #[error("a choice offers 2 to {AGENT_QUESTION_OPTIONS_MAX} options")]
    OptionCount,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_keeps_its_lines_and_replaces_other_controls() {
        let message = AgentTurnMessage::from_text("  Done.\n\n- a\tb\u{7}c\n").unwrap();
        assert_eq!(message.as_ref(), "Done.\n\n- a\tb c");
    }

    #[test]
    fn a_long_message_keeps_its_end() {
        let raw = format!(
            "{}Should I start?",
            "x".repeat(AGENT_TURN_MESSAGE_CHARS_MAX)
        );
        let message = AgentTurnMessage::from_text(&raw).unwrap();
        assert_eq!(
            message.as_ref().chars().count(),
            AGENT_TURN_MESSAGE_CHARS_MAX
        );
        assert!(message.as_ref().starts_with('\u{2026}'));
        assert!(message.as_ref().ends_with("Should I start?"));
    }

    #[test]
    fn a_blank_message_is_none_and_decoding_refuses_unnormalized_text() {
        assert_eq!(AgentTurnMessage::from_text(" \n "), None);
        assert_eq!(
            AgentTurnMessage::try_new(" padded".to_owned()),
            Err(AgentTurnMessageError)
        );
        assert!(AgentTurnMessage::try_new("kept\nas is".to_owned()).is_ok());
    }

    fn text(value: &str) -> AgentText {
        AgentText::from_text(value).unwrap()
    }

    #[test]
    fn a_choice_offers_at_least_two_options() {
        assert_eq!(
            AgentTurnQuestionOptions::try_new(vec![text("only")]),
            Err(AgentTurnQuestionsError::OptionCount)
        );
        let too_many = (0..=AGENT_QUESTION_OPTIONS_MAX)
            .map(|index| text(&index.to_string()))
            .collect();
        assert_eq!(
            AgentTurnQuestionOptions::try_new(too_many),
            Err(AgentTurnQuestionsError::OptionCount)
        );
    }

    #[test]
    fn detected_questions_keep_the_first_ones_and_none_is_no_list() {
        assert_eq!(AgentTurnQuestions::from_detected(Vec::new()), None);
        let many = (0..=AGENT_TURN_QUESTIONS_MAX)
            .map(|index| AgentTurnQuestion::Open(text(&format!("q{index}?"))))
            .collect();
        let kept = AgentTurnQuestions::from_detected(many).unwrap();
        assert_eq!(kept.as_slice().len(), AGENT_TURN_QUESTIONS_MAX);
        assert_eq!(kept.as_slice()[0].text().as_ref(), "q0?");
        assert_eq!(
            AgentTurnQuestions::try_new(Vec::new()),
            Err(AgentTurnQuestionsError::QuestionCount)
        );
    }
}
