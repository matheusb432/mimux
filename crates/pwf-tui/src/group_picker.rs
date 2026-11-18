//! Completes a task's group field from its project's existing groups.

use crossterm::event::{KeyCode, KeyEvent};
use ratatui_textarea::TextArea;

use crate::{keymap::Navigation, text_input};

const QUERY_BYTES_MAX: usize = 4096;

/// One choice in the group selector.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum GroupChoice<'a> {
    /// The typed path, which creates the groups it names.
    New(String),
    Existing(&'a str),
}

impl GroupChoice<'_> {
    pub fn path(&self) -> &str {
        match self {
            Self::New(path) => path,
            Self::Existing(path) => path,
        }
    }
}

pub(super) struct GroupPicker {
    paths: Vec<String>,
    pub query: TextArea<'static>,
    pub selected: usize,
}

impl GroupPicker {
    /// Starts filtering `paths` by the group field's current text.
    pub fn new(paths: Vec<String>, query: &str) -> Self {
        let mut picker = Self {
            paths,
            query: TextArea::default(),
            selected: 0,
        };
        text_input::paste(&mut picker.query, query.trim(), false, QUERY_BYTES_MAX);
        picker
    }

    /// The typed path when no group has it, then existing paths containing it.
    pub fn choices(&self) -> Vec<GroupChoice<'_>> {
        let query = self.query.lines().join(" ");
        let typed = query.trim();
        let folded = typed.to_lowercase().replace('-', "_");
        let mut choices = Vec::new();
        if !typed.is_empty() && !self.paths.contains(&folded) {
            choices.push(GroupChoice::New(typed.to_string()));
        }
        choices.extend(
            self.paths
                .iter()
                .filter(|path| path.contains(&folded))
                .map(|path| GroupChoice::Existing(path)),
        );
        choices
    }

    /// Returns the chosen path on Enter: the selected choice, or the typed text when nothing
    /// matches, such as an empty query that ungroups the task.
    pub fn handle_key(&mut self, key: KeyEvent) -> Option<String> {
        match key.code {
            KeyCode::Enter => {
                let choices = self.choices();
                return Some(choices.get(self.selected).map_or_else(
                    || self.query.lines().join(" ").trim().to_string(),
                    |choice| choice.path().to_string(),
                ));
            }
            KeyCode::Up | KeyCode::Down | KeyCode::Home | KeyCode::End => {
                let count = self.choices().len();
                self.selected = match Navigation::from_fixed_key(key.code) {
                    Some(Navigation::Up) => self.selected.saturating_sub(1),
                    Some(Navigation::Down) => (self.selected + 1).min(count.saturating_sub(1)),
                    Some(Navigation::Last) => count.saturating_sub(1),
                    _ => 0,
                };
            }
            _ => {
                if text_input::input_key(&mut self.query, key, false, QUERY_BYTES_MAX) {
                    self.selected = 0;
                }
            }
        }
        None
    }

    pub fn paste(&mut self, text: &str) {
        text_input::paste(&mut self.query, text, false, QUERY_BYTES_MAX);
        self.selected = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picker(query: &str) -> GroupPicker {
        GroupPicker::new(
            vec![
                "release_prep".into(),
                "release_prep/docs".into(),
                "docs".into(),
            ],
            query,
        )
    }

    #[test]
    fn choices_offer_the_typed_path_then_matching_groups() {
        assert_eq!(
            picker("").choices(),
            [
                GroupChoice::Existing("release_prep"),
                GroupChoice::Existing("release_prep/docs"),
                GroupChoice::Existing("docs"),
            ]
        );
        assert_eq!(
            picker("Release-Prep/").choices(),
            [
                GroupChoice::New("Release-Prep/".into()),
                GroupChoice::Existing("release_prep/docs")
            ]
        );
        assert_eq!(picker("docs").choices().len(), 2);
    }

    #[test]
    fn enter_applies_the_selected_choice_or_the_typed_text() {
        let mut chosen = picker("docs");
        chosen.handle_key(KeyCode::Down.into());
        assert_eq!(
            chosen.handle_key(KeyCode::Enter.into()).as_deref(),
            Some("docs")
        );
        let mut typed = picker("release");
        typed.handle_key(KeyCode::Char('x').into());
        assert_eq!(
            typed.handle_key(KeyCode::Enter.into()).as_deref(),
            Some("releasex")
        );
        let mut cleared = GroupPicker::new(Vec::new(), "");
        assert_eq!(
            cleared.handle_key(KeyCode::Enter.into()).as_deref(),
            Some("")
        );
    }
}
