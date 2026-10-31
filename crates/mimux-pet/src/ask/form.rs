//! The answer form as a state machine of key presses and clicks, apart from the window, so every
//! rule about what may be submitted holds without one: a sheet names only offered labels, each
//! once, other text is trimmed as the mod trims it and bounded, and a single-select question
//! carries exactly one answer.

use std::collections::BTreeSet;

use crate::question::{Answer, PendingQuestion, Question};

const OTHER_TEXT_LENGTH_MAX: usize = 4000;
const BYTE_ORDER_MARK: char = '\u{feff}';

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Question(usize),
    Review,
}

/// A row under a question: one per option, the typed answer, and for multi-select a way on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuestionRow {
    Option(usize),
    Other,
    Next,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReviewRow {
    SubmitAnswers,
    Cancel,
}

impl ReviewRow {
    pub const ALL: [Self; 2] = [Self::SubmitAnswers, Self::Cancel];

    pub fn label(self) -> &'static str {
        match self {
            Self::SubmitAnswers => "Submit answers",
            Self::Cancel => "Cancel",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Input {
    Up,
    Down,
    NextTab,
    PreviousTab,
    /// A number key, matching the numbers the rows are listed with.
    Digit(u32),
    Confirm,
    Toggle,
    Cancel,
    PickTab(Tab),
    PickQuestionRow(QuestionRow),
    PickReviewRow(ReviewRow),
    OtherTextChanged(String),
    OtherTextSubmitted,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Continue,
    Submit(Vec<Answer>),
    Cancel,
}

/// Text typed under "Other", cut to the length the mod accepts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct OtherText(String);

impl OtherText {
    fn from_input(text: &str) -> Self {
        Self(text.chars().take(OTHER_TEXT_LENGTH_MAX).collect())
    }

    fn answer(&self) -> Option<&str> {
        Some(self.0.trim_matches(is_trimmed_by_the_mod)).filter(|text| !text.is_empty())
    }
}

/// The mod refuses other text that JavaScript's `trim` would change. That `trim` strips the byte
/// order mark too; `char::is_whitespace` covers everything else it strips.
fn is_trimmed_by_the_mod(character: char) -> bool {
    character.is_whitespace() || character == BYTE_ORDER_MARK
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SingleChoice {
    Option(usize),
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Choice {
    Single(Option<SingleChoice>),
    /// The indexes of the picked options.
    Multiple(BTreeSet<usize>),
}

/// One question and the answer drafted for it. A picked option index always names one of the
/// question's options.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuestionDraft {
    question: Question,
    choice: Choice,
    other_text: OtherText,
}

impl QuestionDraft {
    fn new(question: Question) -> Self {
        let choice = if question.multi_select {
            Choice::Multiple(BTreeSet::new())
        } else {
            Choice::Single(None)
        };
        Self {
            question,
            choice,
            other_text: OtherText::default(),
        }
    }

    pub fn question(&self) -> &Question {
        &self.question
    }

    pub fn rows(&self) -> Vec<QuestionRow> {
        let mut rows: Vec<QuestionRow> = (0..self.question.options.len())
            .map(QuestionRow::Option)
            .collect();
        rows.push(QuestionRow::Other);
        if self.question.multi_select {
            rows.push(QuestionRow::Next);
        }
        rows
    }

    pub fn is_picked(&self, row: QuestionRow) -> bool {
        match (&self.choice, row) {
            (Choice::Single(choice), QuestionRow::Option(index)) => {
                *choice == Some(SingleChoice::Option(index))
            }
            (Choice::Single(choice), QuestionRow::Other) => *choice == Some(SingleChoice::Other),
            (Choice::Multiple(picked), QuestionRow::Option(index)) => picked.contains(&index),
            (Choice::Multiple(_), QuestionRow::Other) => self.other_text.answer().is_some(),
            (_, QuestionRow::Next) => false,
        }
    }

    pub fn other_text(&self) -> &str {
        &self.other_text.0
    }

    pub fn is_answered(&self) -> bool {
        self.answer().is_some()
    }

    /// The answer as the terminal would report it: labels joined, other text last.
    pub fn answer_summary(&self) -> Option<String> {
        let answer = self.answer()?;
        let mut parts = answer.labels;
        parts.extend(answer.other);
        Some(parts.join(", "))
    }

    fn answer(&self) -> Option<Answer> {
        let other = self.other_text.answer().map(str::to_owned);
        let labels_picked = |is_picked: &dyn Fn(usize) -> bool| {
            unique_labels(
                self.question
                    .options
                    .iter()
                    .enumerate()
                    .filter(|(index, _)| is_picked(*index))
                    .map(|(_, option)| option.label.as_str()),
            )
        };
        match &self.choice {
            Choice::Single(None) => None,
            Choice::Single(Some(SingleChoice::Option(picked))) => Some(Answer {
                labels: labels_picked(&|index| index == *picked),
                other: None,
            }),
            Choice::Single(Some(SingleChoice::Other)) => Some(Answer {
                labels: Vec::new(),
                other: Some(other?),
            }),
            Choice::Multiple(picked) => {
                let labels = labels_picked(&|index| picked.contains(&index));
                (!labels.is_empty() || other.is_some()).then_some(Answer { labels, other })
            }
        }
    }

    /// Picks an option, returning whether that settles the question.
    fn pick_option(&mut self, option_index: usize) -> bool {
        if option_index >= self.question.options.len() {
            return false;
        }
        match &mut self.choice {
            Choice::Single(choice) => {
                *choice = Some(SingleChoice::Option(option_index));
                true
            }
            Choice::Multiple(picked) => {
                if !picked.remove(&option_index) {
                    picked.insert(option_index);
                }
                false
            }
        }
    }

    /// Picks the typed other text, returning whether there was any to pick.
    fn pick_other(&mut self) -> bool {
        if self.other_text.answer().is_none() {
            return false;
        }
        if let Choice::Single(choice) = &mut self.choice {
            *choice = Some(SingleChoice::Other);
        }
        true
    }

    fn set_other_text(&mut self, text: &str) {
        self.other_text = OtherText::from_input(text);
        let is_other_typed = self.other_text.answer().is_some();
        if let Choice::Single(choice) = &mut self.choice {
            match (*choice, is_other_typed) {
                (_, true) => *choice = Some(SingleChoice::Other),
                (Some(SingleChoice::Other), false) => *choice = None,
                _ => {}
            }
        }
    }

    /// Where the cursor lands when the question opens: on its single answer, or its first row.
    fn row_opened(&self) -> QuestionRow {
        match self.choice {
            Choice::Single(Some(SingleChoice::Option(index))) => QuestionRow::Option(index),
            Choice::Single(Some(SingleChoice::Other)) => QuestionRow::Other,
            Choice::Single(None) | Choice::Multiple(_) => QuestionRow::Option(0),
        }
    }
}

/// Labels in order, each once, as the mod requires.
fn unique_labels<'a>(labels: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut unique: Vec<String> = Vec::new();
    for label in labels {
        if !unique.iter().any(|kept| kept == label) {
            unique.push(label.to_owned());
        }
    }
    unique
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cursor {
    Question { index: usize, row: QuestionRow },
    Review(ReviewRow),
}

/// The open tab and what it shows.
pub enum OpenTab<'a> {
    Question {
        index: usize,
        draft: &'a QuestionDraft,
        cursor: QuestionRow,
    },
    Review {
        cursor: ReviewRow,
    },
}

/// One draft per question, 1 to 4 as a pending question holds, and a cursor whose question index
/// always names one of the drafts.
pub struct Form {
    session_label: String,
    drafts: Vec<QuestionDraft>,
    cursor: Cursor,
}

impl Form {
    pub fn new(question: PendingQuestion) -> Self {
        Self {
            session_label: question.session_label,
            drafts: question
                .questions
                .into_iter()
                .map(QuestionDraft::new)
                .collect(),
            cursor: Cursor::Question {
                index: 0,
                row: QuestionRow::Option(0),
            },
        }
    }

    pub fn session_label(&self) -> &str {
        &self.session_label
    }

    pub fn drafts(&self) -> &[QuestionDraft] {
        &self.drafts
    }

    pub fn tab(&self) -> Tab {
        match self.cursor {
            Cursor::Question { index, .. } => Tab::Question(index),
            Cursor::Review(_) => Tab::Review,
        }
    }

    pub fn open_tab(&self) -> OpenTab<'_> {
        match self.cursor {
            Cursor::Question { index, row } => OpenTab::Question {
                index,
                draft: &self.drafts[index],
                cursor: row,
            },
            Cursor::Review(row) => OpenTab::Review { cursor: row },
        }
    }

    pub fn is_complete(&self) -> bool {
        self.drafts.iter().all(QuestionDraft::is_answered)
    }

    pub fn is_other_text_focused(&self) -> bool {
        matches!(
            self.cursor,
            Cursor::Question {
                row: QuestionRow::Other,
                ..
            }
        )
    }

    pub fn apply(&mut self, input: Input) -> Outcome {
        match input {
            Input::Up => self.move_row(-1),
            Input::Down => self.move_row(1),
            Input::NextTab => self.move_tab(1),
            Input::PreviousTab => self.move_tab(-1),
            Input::Digit(number) => return self.press_digit(number),
            Input::Confirm => return self.confirm(),
            Input::Toggle => return self.toggle(),
            Input::Cancel => return Outcome::Cancel,
            Input::PickTab(tab) => self.open(tab),
            Input::PickQuestionRow(row) => return self.pick_question_row(row),
            Input::PickReviewRow(row) => {
                if let Cursor::Review(_) = self.cursor {
                    self.cursor = Cursor::Review(row);
                    return self.confirm();
                }
            }
            Input::OtherTextChanged(text) => self.change_other_text(&text),
            Input::OtherTextSubmitted => {
                if self.is_other_text_focused() {
                    return self.confirm();
                }
            }
        }
        Outcome::Continue
    }

    fn answers(&self) -> Option<Vec<Answer>> {
        self.drafts.iter().map(QuestionDraft::answer).collect()
    }

    fn tabs(&self) -> Vec<Tab> {
        (0..self.drafts.len())
            .map(Tab::Question)
            .chain([Tab::Review])
            .collect()
    }

    fn move_row(&mut self, step: isize) {
        match self.cursor {
            Cursor::Question { index, row } => {
                if let Some(row) = step_within(&self.drafts[index].rows(), row, step) {
                    self.cursor = Cursor::Question { index, row };
                }
            }
            Cursor::Review(row) => {
                if let Some(row) = step_within(&ReviewRow::ALL, row, step) {
                    self.cursor = Cursor::Review(row);
                }
            }
        }
    }

    fn move_tab(&mut self, step: isize) {
        if let Some(tab) = step_within(&self.tabs(), self.tab(), step) {
            self.open(tab);
        }
    }

    /// Opens `tab`; a question tab the form lacks stays shut.
    fn open(&mut self, tab: Tab) {
        self.cursor = match tab {
            Tab::Question(index) => {
                let Some(draft) = self.drafts.get(index) else {
                    return;
                };
                Cursor::Question {
                    index,
                    row: draft.row_opened(),
                }
            }
            Tab::Review => Cursor::Review(ReviewRow::SubmitAnswers),
        };
    }

    fn pick_question_row(&mut self, row: QuestionRow) -> Outcome {
        let Cursor::Question { index, .. } = self.cursor else {
            return Outcome::Continue;
        };
        if !self.drafts[index].rows().contains(&row) {
            return Outcome::Continue;
        }
        self.cursor = Cursor::Question { index, row };
        self.confirm()
    }

    fn press_digit(&mut self, number: u32) -> Outcome {
        let Some(row_index) = usize::try_from(number)
            .ok()
            .and_then(|number| number.checked_sub(1))
        else {
            return Outcome::Continue;
        };
        match self.cursor {
            Cursor::Question { index, .. } => {
                let numbered_rows: Vec<QuestionRow> = self.drafts[index]
                    .rows()
                    .into_iter()
                    .filter(|row| *row != QuestionRow::Next)
                    .collect();
                let Some(row) = numbered_rows.get(row_index).copied() else {
                    return Outcome::Continue;
                };
                self.cursor = Cursor::Question { index, row };
                match row {
                    QuestionRow::Other => Outcome::Continue,
                    QuestionRow::Option(_) | QuestionRow::Next => self.confirm(),
                }
            }
            Cursor::Review(_) => {
                let Some(row) = ReviewRow::ALL.get(row_index).copied() else {
                    return Outcome::Continue;
                };
                self.cursor = Cursor::Review(row);
                self.confirm()
            }
        }
    }

    fn confirm(&mut self) -> Outcome {
        match self.cursor {
            Cursor::Question { index, row } => {
                let draft = &mut self.drafts[index];
                let is_settled = match row {
                    QuestionRow::Option(option_index) => draft.pick_option(option_index),
                    QuestionRow::Other => draft.pick_other(),
                    QuestionRow::Next => true,
                };
                if is_settled {
                    self.move_tab(1);
                }
                Outcome::Continue
            }
            Cursor::Review(ReviewRow::SubmitAnswers) => {
                if let Some(sheet) = self.answers() {
                    return Outcome::Submit(sheet);
                }
                if let Some(unanswered) = self.drafts.iter().position(|draft| !draft.is_answered())
                {
                    self.open(Tab::Question(unanswered));
                }
                Outcome::Continue
            }
            Cursor::Review(ReviewRow::Cancel) => Outcome::Cancel,
        }
    }

    /// Space toggles a multi-select option and does nothing elsewhere.
    fn toggle(&mut self) -> Outcome {
        match self.cursor {
            Cursor::Question {
                index,
                row: QuestionRow::Option(_),
            } if self.drafts[index].question.multi_select => self.confirm(),
            Cursor::Question { .. } | Cursor::Review(_) => Outcome::Continue,
        }
    }

    fn change_other_text(&mut self, text: &str) {
        if let Cursor::Question { index, .. } = self.cursor {
            self.drafts[index].set_other_text(text);
            self.cursor = Cursor::Question {
                index,
                row: QuestionRow::Other,
            };
        }
    }
}

/// The item `step` places from `current`, stopping at either end.
fn step_within<T: Copy + PartialEq>(items: &[T], current: T, step: isize) -> Option<T> {
    let index = items.iter().position(|item| *item == current)?;
    let index_last = items.len().checked_sub(1)?;
    items
        .get(index.saturating_add_signed(step).min(index_last))
        .copied()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::question::QuestionOption;

    /// What JavaScript's `trim` strips: ECMAScript's white space and line terminators.
    const JAVASCRIPT_TRIMMED: [char; 25] = [
        '\u{9}', '\u{a}', '\u{b}', '\u{c}', '\u{d}', ' ', '\u{a0}', '\u{1680}', '\u{2000}',
        '\u{2001}', '\u{2002}', '\u{2003}', '\u{2004}', '\u{2005}', '\u{2006}', '\u{2007}',
        '\u{2008}', '\u{2009}', '\u{200a}', '\u{2028}', '\u{2029}', '\u{202f}', '\u{205f}',
        '\u{3000}', '\u{feff}',
    ];

    fn question(text: &str, multi_select: bool, labels: &[&str]) -> Question {
        Question {
            question: text.to_owned(),
            header: text.to_owned(),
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

    fn pending(questions: Vec<Question>) -> PendingQuestion {
        PendingQuestion::try_new(
            mimux_models::agents::AgentActivityRevision::new(3),
            "garden".to_owned(),
            questions,
        )
        .unwrap()
    }

    fn form(questions: Vec<Question>) -> Form {
        Form::new(pending(questions))
    }

    fn soil_and_tools() -> Form {
        form(vec![
            question("Which soil?", false, &["Loam", "Clay"]),
            question("Which tools?", true, &["Spade", "Rake", "Hoe"]),
        ])
    }

    fn answer(labels: &[&str], other: Option<&str>) -> Answer {
        Answer {
            labels: labels.iter().map(|label| (*label).to_owned()).collect(),
            other: other.map(str::to_owned),
        }
    }

    fn submitted(answers: Vec<Answer>) -> Outcome {
        Outcome::Submit(answers)
    }

    fn summary(form: &Form, index: usize) -> Option<String> {
        form.drafts()[index].answer_summary()
    }

    fn javascript_trim(text: &str) -> &str {
        text.trim_matches(|character| JAVASCRIPT_TRIMMED.contains(&character))
    }

    /// The mod's `answerTextOf` and `isOtherAnswer`: whether it takes `answer` for `question`.
    fn is_answer_accepted_by_the_mod(question: &Question, answer: &Answer) -> bool {
        let are_labels_distinct =
            answer.labels.iter().collect::<BTreeSet<_>>().len() == answer.labels.len();
        let are_labels_offered = answer
            .labels
            .iter()
            .all(|label| question.options.iter().any(|option| option.label == *label));
        let is_other_valid = answer.other.as_deref().is_none_or(|other| {
            !other.is_empty()
                && other == javascript_trim(other)
                && other.chars().count() <= OTHER_TEXT_LENGTH_MAX
        });
        let choice_count = answer.labels.len() + usize::from(answer.other.is_some());
        let is_choice_count_valid = if question.multi_select {
            choice_count > 0
        } else {
            choice_count == 1
        };
        are_labels_distinct && are_labels_offered && is_other_valid && is_choice_count_valid
    }

    /// Whether the mod would take `answers`, and the server too.
    fn are_answers_accepted(answers: &[Answer], question: &PendingQuestion) -> bool {
        answers.len() == question.questions.len()
            && question
                .questions
                .iter()
                .zip(answers)
                .all(|(asked, answer)| is_answer_accepted_by_the_mod(asked, answer))
            && question.agent_answer(answers).is_some()
    }

    #[test]
    fn picking_a_single_option_moves_to_the_next_question() {
        let mut form = soil_and_tools();

        assert_eq!(form.apply(Input::Down), Outcome::Continue);
        assert_eq!(form.apply(Input::Confirm), Outcome::Continue);

        assert_eq!(form.tab(), Tab::Question(1));
        assert_eq!(summary(&form, 0).as_deref(), Some("Clay"));
    }

    #[test]
    fn digits_pick_options_and_the_review_submits_every_answer() {
        let mut form = soil_and_tools();

        form.apply(Input::Digit(1));
        form.apply(Input::Digit(3));
        form.apply(Input::Digit(1));
        form.apply(Input::NextTab);

        assert_eq!(form.cursor, Cursor::Review(ReviewRow::SubmitAnswers));
        assert_eq!(
            form.apply(Input::Confirm),
            submitted(vec![
                answer(&["Loam"], None),
                answer(&["Spade", "Hoe"], None)
            ])
        );
    }

    #[test]
    fn multi_select_toggles_options_off_again() {
        let mut form = soil_and_tools();
        form.apply(Input::PickTab(Tab::Question(1)));

        form.apply(Input::Toggle);
        form.apply(Input::Toggle);

        assert!(!form.drafts()[1].is_answered());
        assert_eq!(form.tab(), Tab::Question(1));
    }

    #[test]
    fn space_does_nothing_on_a_single_select_question() {
        let mut form = soil_and_tools();

        assert_eq!(form.apply(Input::Toggle), Outcome::Continue);

        assert!(!form.drafts()[0].is_answered());
        assert_eq!(form.tab(), Tab::Question(0));
    }

    #[test]
    fn single_select_other_text_replaces_the_picked_option() {
        let mut form = soil_and_tools();
        form.apply(Input::Digit(2));
        form.apply(Input::PickTab(Tab::Question(0)));
        assert_eq!(
            form.cursor,
            Cursor::Question {
                index: 0,
                row: QuestionRow::Option(1)
            }
        );

        form.apply(Input::Digit(3));
        assert!(form.is_other_text_focused());
        form.apply(Input::OtherTextChanged("  peat moss  ".to_owned()));
        form.apply(Input::OtherTextSubmitted);

        assert_eq!(form.tab(), Tab::Question(1));
        assert!(!form.drafts()[0].is_picked(QuestionRow::Option(1)));
        assert_eq!(summary(&form, 0).as_deref(), Some("peat moss"));
    }

    #[test]
    fn blank_other_text_does_not_answer() {
        for blank in ["   ", "\u{feff}", " \u{feff}\u{3000} "] {
            let mut form = soil_and_tools();
            form.apply(Input::PickQuestionRow(QuestionRow::Other));
            form.apply(Input::OtherTextChanged(blank.to_owned()));

            assert_eq!(form.apply(Input::OtherTextSubmitted), Outcome::Continue);

            assert_eq!(form.tab(), Tab::Question(0), "{blank:?}");
            assert!(!form.drafts()[0].is_answered(), "{blank:?}");
        }
    }

    #[test]
    fn a_byte_order_mark_around_other_text_is_trimmed_like_the_mod_trims() {
        let mut form = soil_and_tools();
        form.apply(Input::OtherTextChanged(
            "\u{feff}peat moss\u{feff}".to_owned(),
        ));

        assert_eq!(summary(&form, 0).as_deref(), Some("peat moss"));
    }

    #[test]
    fn clearing_other_text_unpicks_other() {
        let mut form = soil_and_tools();
        form.apply(Input::OtherTextChanged("peat".to_owned()));
        assert!(form.drafts()[0].is_picked(QuestionRow::Other));

        form.apply(Input::OtherTextChanged(String::new()));

        assert!(!form.drafts()[0].is_answered());
    }

    #[test]
    fn multi_select_carries_labels_and_other_text_together() {
        let mut form = soil_and_tools();
        form.apply(Input::Digit(1));
        form.apply(Input::Digit(2));
        form.apply(Input::PickQuestionRow(QuestionRow::Other));
        form.apply(Input::OtherTextChanged("trowel".to_owned()));
        form.apply(Input::Down);
        form.apply(Input::Confirm);

        assert_eq!(form.tab(), Tab::Review);
        assert_eq!(
            form.apply(Input::PickReviewRow(ReviewRow::SubmitAnswers)),
            submitted(vec![
                answer(&["Loam"], None),
                answer(&["Rake"], Some("trowel"))
            ])
        );
    }

    #[test]
    fn other_text_is_cut_to_the_accepted_length() {
        let mut form = soil_and_tools();

        form.apply(Input::OtherTextChanged(
            "é".repeat(OTHER_TEXT_LENGTH_MAX + 10),
        ));

        assert_eq!(
            form.drafts()[0].other_text().chars().count(),
            OTHER_TEXT_LENGTH_MAX
        );
    }

    #[test]
    fn submitting_an_incomplete_form_opens_the_first_unanswered_question() {
        let mut form = soil_and_tools();
        form.apply(Input::Digit(1));
        form.apply(Input::PickTab(Tab::Review));

        assert_eq!(form.apply(Input::Digit(1)), Outcome::Continue);

        assert_eq!(form.tab(), Tab::Question(1));
        assert!(!form.is_complete());
    }

    #[test]
    fn repeated_labels_are_sent_once() {
        let mut form = form(vec![question("Which?", true, &["Same", "Same"])]);
        form.apply(Input::Digit(1));
        form.apply(Input::Digit(2));
        form.apply(Input::PickTab(Tab::Review));

        assert_eq!(
            form.apply(Input::Confirm),
            submitted(vec![answer(&["Same"], None)])
        );
    }

    #[test]
    fn cancel_and_escape_leave_without_a_sheet() {
        let mut form = soil_and_tools();
        form.apply(Input::PickTab(Tab::Review));

        assert_eq!(form.apply(Input::Digit(2)), Outcome::Cancel);
        assert_eq!(form.apply(Input::Cancel), Outcome::Cancel);
    }

    #[test]
    fn navigation_stops_at_the_edges() {
        let mut form = soil_and_tools();

        form.apply(Input::Up);
        form.apply(Input::PreviousTab);
        assert_eq!(
            form.cursor,
            Cursor::Question {
                index: 0,
                row: QuestionRow::Option(0)
            }
        );

        for _ in 0..5 {
            form.apply(Input::Down);
            form.apply(Input::NextTab);
        }
        assert_eq!(form.cursor, Cursor::Review(ReviewRow::SubmitAnswers));
        form.apply(Input::Down);
        form.apply(Input::Down);
        assert_eq!(form.cursor, Cursor::Review(ReviewRow::Cancel));
    }

    #[test]
    fn rows_and_tabs_the_form_lacks_are_ignored() {
        let mut form = soil_and_tools();

        assert_eq!(form.apply(Input::Digit(9)), Outcome::Continue);
        assert_eq!(form.apply(Input::Digit(0)), Outcome::Continue);
        form.apply(Input::PickTab(Tab::Question(7)));
        form.apply(Input::PickQuestionRow(QuestionRow::Next));
        form.apply(Input::PickQuestionRow(QuestionRow::Option(5)));
        form.apply(Input::PickReviewRow(ReviewRow::Cancel));

        assert_eq!(
            form.cursor,
            Cursor::Question {
                index: 0,
                row: QuestionRow::Option(0)
            }
        );
        assert!(!form.drafts()[0].is_answered());
    }

    #[test]
    fn every_submitted_sheet_passes_the_mods_checks() {
        let typed_answers = [
            "peat moss",
            "\u{feff}peat moss",
            "peat moss\u{feff}",
            "\u{a0}peat\u{3000}",
            "\u{85}peat\u{2028}",
            "\t peat moss \r\n",
            "pe\u{feff}at",
        ];
        for typed in typed_answers {
            let question = pending(vec![
                question("Which soil?", false, &["Loam", "Clay"]),
                question("Which tools?", true, &["Spade", "Same", "Same"]),
            ]);
            let mut form = Form::new(question.clone());
            form.apply(Input::Digit(3));
            form.apply(Input::OtherTextChanged(typed.to_owned()));
            form.apply(Input::OtherTextSubmitted);
            form.apply(Input::Digit(2));
            form.apply(Input::Digit(3));
            form.apply(Input::PickQuestionRow(QuestionRow::Other));
            form.apply(Input::OtherTextChanged(typed.to_owned()));
            form.apply(Input::PickTab(Tab::Review));

            let outcome = form.apply(Input::Confirm);
            assert!(
                matches!(&outcome, Outcome::Submit(answers) if are_answers_accepted(answers, &question)),
                "{typed:?}: {outcome:?}"
            );
        }
    }
}
