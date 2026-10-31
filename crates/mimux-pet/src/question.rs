//! The question an agent waits on, as the answer form shows it, and the answer the form returns,
//! which the server types into the agent's dialog. An answer names the activity revision it
//! answers, so the server refuses it once the agent moved on.

use mimux_models::agents::{
    AgentActivityRevision, AgentAnswer, AgentFreeAnswer, AgentQuestionAnswer, AgentQuestionAnswers,
};

const QUESTION_COUNT_MAX: usize = 4;
const OPTION_COUNT_MIN: usize = 2;
const OPTION_COUNT_MAX: usize = 4;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuestionOption {
    pub label: String,
    pub description: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Question {
    pub question: String,
    pub header: String,
    pub multi_select: bool,
    pub options: Vec<QuestionOption>,
}

/// A question the desk can answer: 1 to 4 questions of 2 to 4 options each.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingQuestion {
    pub revision: AgentActivityRevision,
    pub session_label: String,
    pub questions: Vec<Question>,
}

impl PendingQuestion {
    pub fn try_new(
        revision: AgentActivityRevision,
        session_label: String,
        questions: Vec<Question>,
    ) -> Option<Self> {
        let has_valid_options = |question: &Question| {
            (OPTION_COUNT_MIN..=OPTION_COUNT_MAX).contains(&question.options.len())
        };
        let is_answerable = !questions.is_empty()
            && questions.len() <= QUESTION_COUNT_MAX
            && questions.iter().all(has_valid_options);
        is_answerable.then_some(Self {
            revision,
            session_label,
            questions,
        })
    }

    /// The server's answer for the form's `answers`, one per question in order, or `None` when
    /// they do not fit the questions.
    pub fn agent_answer(&self, answers: &[Answer]) -> Option<AgentAnswer> {
        if answers.len() != self.questions.len() {
            return None;
        }
        let answers = self
            .questions
            .iter()
            .zip(answers)
            .map(|(question, answer)| {
                let options = answer
                    .labels
                    .iter()
                    .map(|label| {
                        let index = question
                            .options
                            .iter()
                            .position(|option| &option.label == label)?;
                        u8::try_from(index).ok()
                    })
                    .collect::<Option<Vec<_>>>()?;
                let free = answer
                    .other
                    .clone()
                    .map(AgentFreeAnswer::try_new)
                    .transpose()
                    .ok()?;
                AgentQuestionAnswer::try_new(options, free).ok()
            })
            .collect::<Option<Vec<_>>>()?;
        AgentQuestionAnswers::try_new(answers)
            .ok()
            .map(AgentAnswer::Questions)
    }
}

/// One question's answer: the chosen option labels, and text typed under "Other".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answer {
    pub labels: Vec<String>,
    pub other: Option<String>,
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use super::*;

    fn question(multi_select: bool, labels: &[&str]) -> Question {
        Question {
            question: "Which soup?".to_owned(),
            header: "Lunch".to_owned(),
            multi_select,
            options: labels
                .iter()
                .map(|label| QuestionOption {
                    label: (*label).to_owned(),
                    description: String::new(),
                })
                .collect(),
        }
    }

    fn pending(questions: Vec<Question>) -> Option<PendingQuestion> {
        PendingQuestion::try_new(
            AgentActivityRevision::new(3),
            "garden".to_owned(),
            questions,
        )
    }

    #[test]
    fn the_form_shows_one_to_four_questions_of_two_to_four_options() {
        assert!(pending(vec![question(false, &["Pea", "Leek"])]).is_some());
        assert!(pending(vec![question(false, &["Pea"])]).is_none());
        assert!(pending(vec![question(false, &["A", "B", "C", "D", "E"])]).is_none());
        assert!(pending(Vec::new()).is_none());
        assert!(pending(vec![question(false, &["Pea", "Leek"]); 5]).is_none());
    }

    #[test]
    fn answers_become_option_numbers_and_free_text_in_question_order() {
        let pending = pending(vec![
            question(false, &["Pea", "Leek"]),
            question(true, &["Bread", "Salad", "Rice"]),
        ])
        .unwrap();
        let answers = [
            Answer {
                labels: vec!["Leek".to_owned()],
                other: None,
            },
            Answer {
                labels: vec!["Rice".to_owned(), "Bread".to_owned()],
                other: Some("and olives".to_owned()),
            },
        ];

        let expected: AgentQuestionAnswers = "1;2,0:and%20olives".parse().unwrap();
        assert_eq!(
            pending.agent_answer(&answers),
            Some(AgentAnswer::Questions(expected))
        );
        assert_eq!(pending.agent_answer(&answers[..1]), None);
        let unknown = [
            answers[0].clone(),
            Answer {
                labels: vec!["Soup".to_owned()],
                other: None,
            },
        ];
        assert_eq!(pending.agent_answer(&unknown), None);
    }
}
