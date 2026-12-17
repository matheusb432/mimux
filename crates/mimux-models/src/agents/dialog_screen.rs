//! What an agent's terminal shows of Claude Code's dialogs, read from its screen's text, which
//! answers check before typing into the dialog they believe it shows.

use super::{AgentPending, AgentQuestions};

/// The fewest characters of a question, spaces aside, that a screen shows before cutting the rest
/// with an ellipsis, for the question to count as shown.
const QUESTION_SHOWN_CHARS_MIN: usize = 32;
/// The fewest characters of a line that rules off Claude Code's dialog from the conversation.
const RULE_CHARS_MIN: usize = 8;
/// The character Claude Code draws a question's text behind, and truncated text ends with.
const QUESTION_BORDER: char = '\u{2502}';
const ELLIPSIS: char = '\u{2026}';
/// How a permission dialog asks, as in "Do you want to proceed?".
const PERMISSION_PROMPT_START: &str = "Do you want";

/// The part of an agent's screen below the last rule across it, where Claude Code draws its
/// dialog, or the whole screen when no rule shows.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AgentDialogScreen {
    /// The dialog's text without spaces, line breaks, or question borders, which wrapping moves.
    text: String,
    question_dialog: bool,
    permission_dialog: bool,
}

impl AgentDialogScreen {
    /// Reads the text a terminal shows, one line per row.
    #[must_use]
    pub fn from_pane_text(screen: &str) -> Self {
        let lines: Vec<&str> = screen.lines().collect();
        let dialog_start = lines
            .iter()
            .rposition(|line| is_rule(line))
            .map_or(0, |rule| rule + 1);
        let dialog = &lines[dialog_start..];
        Self {
            text: dialog.iter().flat_map(|line| comparable(line)).collect(),
            question_dialog: dialog
                .iter()
                .any(|line| line.trim_start().starts_with(QUESTION_BORDER)),
            permission_dialog: dialog
                .iter()
                .any(|line| line.trim_start().starts_with(PERMISSION_PROMPT_START)),
        }
    }

    /// Whether the screen shows `pending`'s dialog: one of its questions, or for a permission
    /// request any dialog but a question dialog, since permission dialogs share their keys.
    #[must_use]
    pub fn shows(&self, pending: &AgentPending) -> bool {
        match pending {
            AgentPending::Questions(questions) => self.shows_questions(questions),
            AgentPending::Permission(_) => !self.question_dialog,
            AgentPending::Input(_) => true,
        }
    }

    /// Whether the screen shows a question of `questions`, whole or cut short with an ellipsis.
    #[must_use]
    pub fn shows_questions(&self, questions: &AgentQuestions) -> bool {
        questions
            .as_slice()
            .iter()
            .any(|question| self.shows_text(question.text().as_ref()))
    }

    /// Whether the screen shows a question dialog, whichever it asks.
    #[must_use]
    pub const fn shows_question_dialog(&self) -> bool {
        self.question_dialog
    }

    /// Whether the screen shows a permission dialog and no question dialog.
    #[must_use]
    pub const fn shows_permission_dialog(&self) -> bool {
        self.permission_dialog && !self.question_dialog
    }

    fn shows_text(&self, text: &str) -> bool {
        let text: Vec<char> = comparable(text.trim_end_matches(ELLIPSIS)).collect();
        if text.is_empty() {
            return false;
        }
        if self.text.contains(&String::from_iter(&text)) {
            return true;
        }
        (QUESTION_SHOWN_CHARS_MIN..text.len()).rev().any(|shown| {
            let mut cut: String = text[..shown].iter().collect();
            cut.push(ELLIPSIS);
            self.text.contains(&cut)
        })
    }
}

fn is_rule(line: &str) -> bool {
    let line = line.trim();
    line.chars().count() >= RULE_CHARS_MIN && line.chars().all(|character| character == '\u{2500}')
}

fn comparable(text: &str) -> impl Iterator<Item = char> + '_ {
    text.chars()
        .filter(|character| !character.is_whitespace() && *character != QUESTION_BORDER)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::{AgentQuestion, AgentStep, AgentText, AgentToolName};

    const RULE: &str = "──────────────────────────────────────────────";

    fn question(text: &str) -> AgentQuestions {
        let label = |raw: &str| AgentText::from_text(raw).unwrap();
        AgentQuestions::try_new(vec![
            AgentQuestion::try_new(
                None,
                AgentText::from_text(text).unwrap(),
                false,
                vec![label("Apples"), label("Pears")],
            )
            .unwrap(),
        ])
        .unwrap()
    }

    fn permission() -> AgentPending {
        AgentPending::Permission(AgentStep {
            tool: AgentToolName::from_text("Write").unwrap(),
            summary: AgentText::from_text("notes.txt"),
        })
    }

    fn question_dialog(question_lines: &[&str]) -> String {
        let mut screen = vec![
            "❯ Plan the shopping".to_owned(),
            "  ⎿  Write(notes.txt)".to_owned(),
            RULE.to_owned(),
            "  Ask · Fruit".to_owned(),
            String::new(),
        ];
        screen.extend(question_lines.iter().map(|line| format!("  │ {line}")));
        screen.extend(
            [
                "  ❯ 1. Apples",
                "       red",
                "    2. Pears",
                "    3. Type something else",
                "",
                "  ↑/↓ to navigate · enter to select · esc to cancel",
            ]
            .map(str::to_owned),
        );
        screen.join("\n")
    }

    const FRUIT: &str = "Which fruit should the grocery list start with when the family shops on \
                         Saturday morning?";

    #[test]
    fn a_question_shows_however_the_screen_wraps_it() {
        let wide = AgentDialogScreen::from_pane_text(&question_dialog(&[
            "Which fruit should the grocery list start with when the family shops on",
            "Saturday morning?",
        ]));
        let narrow = AgentDialogScreen::from_pane_text(&question_dialog(&[
            "Which fruit should the",
            "grocery list start with",
            "when the family shops",
            "on Saturday mor",
            "ning?",
        ]));
        for screen in [wide, narrow] {
            assert!(screen.shows(&AgentPending::Questions(question(FRUIT))));
            assert!(!screen.shows(&AgentPending::Questions(question("Which size?"))));
            assert!(!screen.shows(&permission()));
        }
    }

    #[test]
    fn a_question_cut_short_with_an_ellipsis_still_shows() {
        let cut = AgentDialogScreen::from_pane_text(&question_dialog(&[
            "Which fruit should the grocery list start with when the…",
        ]));
        assert!(cut.shows_questions(&question(FRUIT)));
        let too_short = AgentDialogScreen::from_pane_text(&question_dialog(&["Which fruit…"]));
        assert!(!too_short.shows_questions(&question(FRUIT)));

        let long = format!("Keep {}or drop them?", "beans and rice, ".repeat(20));
        let reported = question(&long);
        assert!(reported.as_slice()[0].text().as_ref().ends_with('…'));
        let whole = AgentDialogScreen::from_pane_text(&question_dialog(&[&long]));
        assert!(whole.shows_questions(&reported));
    }

    #[test]
    fn only_the_dialog_below_the_last_rule_counts() {
        let screen = format!(
            "● Answered Claude's questions:\n  ⎿  · {FRUIT} → Apples\n{RULE}\n❯ \n{RULE}\n  Sonnet"
        );
        let idle = AgentDialogScreen::from_pane_text(&screen);
        assert!(!idle.shows_questions(&question(FRUIT)));
        assert!(!idle.shows_question_dialog());
        assert!(idle.shows(&permission()));

        let unruled = AgentDialogScreen::from_pane_text(&format!("  │ {FRUIT}\n  ❯ 1. Apples"));
        assert!(unruled.shows_questions(&question(FRUIT)));
    }

    #[test]
    fn a_permission_dialog_is_told_from_a_question_dialog() {
        let screen = [
            "● Writing notes.txt",
            RULE,
            " Create file",
            " notes.txt",
            "╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌",
            "  1 hello",
            "╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌",
            "",
            " Do you want to create notes.txt?",
            " ❯ 1. Yes",
            "   3. No",
        ]
        .join("\n");
        let screen = AgentDialogScreen::from_pane_text(&screen);
        assert!(screen.shows_permission_dialog());
        assert!(screen.shows(&permission()));
        assert!(!screen.shows_questions(&question(FRUIT)));

        let asking = AgentDialogScreen::from_pane_text(&question_dialog(&[FRUIT]));
        assert!(asking.shows_question_dialog());
        assert!(!asking.shows_permission_dialog());
    }
}
