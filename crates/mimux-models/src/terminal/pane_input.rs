//! What callers type into a pane: literal text, named keys, and shell command lines.

use std::{fmt, str::FromStr};

use thiserror::Error;

use crate::TerminalNamedKey;

/// Bounds the literal text typed in one request.
pub const TERMINAL_INPUT_TEXT_BYTES_MAX: usize = 8 * 1024;
/// Bounds the named keys typed in one request.
pub const TERMINAL_INPUT_KEYS_MAX: usize = 32;
/// Bounds a command line typed into a shell.
pub const TERMINAL_COMMAND_LINE_BYTES_MAX: usize = 4 * 1024;

/// A key typed by name, spelled as tmux's `send-keys` names it.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum TerminalInputKey {
    Named(TerminalNamedKey),
    /// Shift+Tab.
    BackTab,
    /// Ctrl with a letter, such as Ctrl+C.
    Control(TerminalControlLetter),
}

/// The tmux name of `key`.
const fn named_key_name(key: TerminalNamedKey) -> &'static str {
    match key {
        TerminalNamedKey::Enter => "Enter",
        TerminalNamedKey::Escape => "Escape",
        TerminalNamedKey::Tab => "Tab",
        TerminalNamedKey::Backspace => "BSpace",
        TerminalNamedKey::ArrowUp => "Up",
        TerminalNamedKey::ArrowDown => "Down",
        TerminalNamedKey::ArrowLeft => "Left",
        TerminalNamedKey::ArrowRight => "Right",
        TerminalNamedKey::Home => "Home",
        TerminalNamedKey::End => "End",
        TerminalNamedKey::PageUp => "PPage",
        TerminalNamedKey::PageDown => "NPage",
        TerminalNamedKey::Insert => "IC",
        TerminalNamedKey::Delete => "DC",
        TerminalNamedKey::F1 => "F1",
        TerminalNamedKey::F2 => "F2",
        TerminalNamedKey::F3 => "F3",
        TerminalNamedKey::F4 => "F4",
        TerminalNamedKey::F5 => "F5",
        TerminalNamedKey::F6 => "F6",
        TerminalNamedKey::F7 => "F7",
        TerminalNamedKey::F8 => "F8",
        TerminalNamedKey::F9 => "F9",
        TerminalNamedKey::F10 => "F10",
        TerminalNamedKey::F11 => "F11",
        TerminalNamedKey::F12 => "F12",
    }
}
const BACK_TAB_NAME: &str = "BTab";
/// Other spellings accepted for named keys, including tmux's own.
const NAMED_KEY_ALIASES: [(&str, TerminalNamedKey); 8] = [
    ("Esc", TerminalNamedKey::Escape),
    ("Backspace", TerminalNamedKey::Backspace),
    ("PageUp", TerminalNamedKey::PageUp),
    ("PgUp", TerminalNamedKey::PageUp),
    ("PageDown", TerminalNamedKey::PageDown),
    ("PgDn", TerminalNamedKey::PageDown),
    ("Insert", TerminalNamedKey::Insert),
    ("Delete", TerminalNamedKey::Delete),
];
const CONTROL_PREFIX: &str = "C-";

impl FromStr for TerminalInputKey {
    type Err = TerminalInputKeyError;

    /// Reads a key's tmux name, such as `Enter`, `BSpace`, `PPage`, `F5`, `BTab`, or `C-c`, or one
    /// of a few other spellings such as `Esc` and `PageUp`, ignoring ASCII case.
    fn from_str(name: &str) -> Result<Self, Self::Err> {
        let unknown = || TerminalInputKeyError {
            name: name.chars().take(32).collect(),
        };
        if let Some(letter) = name
            .get(..CONTROL_PREFIX.len())
            .filter(|prefix| prefix.eq_ignore_ascii_case(CONTROL_PREFIX))
            .and_then(|_| name.get(CONTROL_PREFIX.len()..))
        {
            let mut characters = letter.chars();
            return match (characters.next(), characters.next()) {
                (Some(letter), None) => TerminalControlLetter::try_new(letter)
                    .map(Self::Control)
                    .ok_or_else(unknown),
                _ => Err(unknown()),
            };
        }
        if name.eq_ignore_ascii_case(BACK_TAB_NAME) {
            return Ok(Self::BackTab);
        }
        TerminalNamedKey::ALL
            .into_iter()
            .map(|key| (named_key_name(key), key))
            .chain(NAMED_KEY_ALIASES)
            .find(|(spelling, _)| spelling.eq_ignore_ascii_case(name))
            .map(|(_, key)| Self::Named(key))
            .ok_or_else(unknown)
    }
}

impl fmt::Display for TerminalInputKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Named(key) => formatter.write_str(named_key_name(*key)),
            Self::BackTab => formatter.write_str(BACK_TAB_NAME),
            Self::Control(letter) => write!(formatter, "{CONTROL_PREFIX}{}", letter.get()),
        }
    }
}

#[derive(Debug, Error, Eq, PartialEq)]
#[error(
    "unknown key {name:?}; expected a tmux key name such as Enter, Escape, Tab, BTab, BSpace, Up, \
     Down, Left, Right, Home, End, PPage, NPage, IC, DC, F1 to F12, or C-a to C-z"
)]
pub struct TerminalInputKeyError {
    name: String,
}

/// A lowercase ASCII letter typed with Ctrl.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct TerminalControlLetter(char);

impl TerminalControlLetter {
    /// Accepts an ASCII letter in either case.
    #[must_use]
    pub fn try_new(letter: char) -> Option<Self> {
        letter
            .is_ascii_alphabetic()
            .then(|| Self(letter.to_ascii_lowercase()))
    }

    #[must_use]
    pub const fn get(self) -> char {
        self.0
    }
}

/// Text typed literally into a pane; besides tab and newline, control keys are typed by name.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TerminalInputText(String);

impl TerminalInputText {
    /// Accepts non-empty text of at most [`TERMINAL_INPUT_TEXT_BYTES_MAX`] bytes without control
    /// characters other than tab and newline.
    ///
    /// # Errors
    ///
    /// Returns an error for empty, oversized, or control text.
    pub fn try_new(text: String) -> Result<Self, TerminalInputTextError> {
        if text.is_empty() {
            return Err(TerminalInputTextError::Empty);
        }
        if text.len() > TERMINAL_INPUT_TEXT_BYTES_MAX {
            return Err(TerminalInputTextError::TooLong);
        }
        if text
            .chars()
            .any(|character| character.is_control() && !matches!(character, '\t' | '\n'))
        {
            return Err(TerminalInputTextError::ControlCharacter);
        }
        Ok(Self(text))
    }
}

impl AsRef<str> for TerminalInputText {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl From<TerminalCommandLine> for TerminalInputText {
    fn from(line: TerminalCommandLine) -> Self {
        Self(line.0)
    }
}

#[derive(Debug, Error, Eq, PartialEq)]
pub enum TerminalInputTextError {
    #[error("the text is empty")]
    Empty,
    #[error("the text exceeds {TERMINAL_INPUT_TEXT_BYTES_MAX} bytes")]
    TooLong,
    #[error("the text holds control characters other than tab and newline; type them as keys")]
    ControlCharacter,
}

/// One shell command line, typed as written into a shell and submitted with Enter.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TerminalCommandLine(String);

impl TerminalCommandLine {
    /// Accepts a line with something besides whitespace, of at most
    /// [`TERMINAL_COMMAND_LINE_BYTES_MAX`] bytes, without control characters such as newlines.
    ///
    /// # Errors
    ///
    /// Returns an error for blank, oversized, or multi-line commands.
    pub fn try_new(line: String) -> Result<Self, TerminalCommandLineError> {
        if line.trim().is_empty() {
            return Err(TerminalCommandLineError::Blank);
        }
        if line.len() > TERMINAL_COMMAND_LINE_BYTES_MAX {
            return Err(TerminalCommandLineError::TooLong);
        }
        if line.chars().any(char::is_control) {
            return Err(TerminalCommandLineError::ControlCharacter);
        }
        Ok(Self(line))
    }
}

impl TerminalCommandLine {
    /// `words` separated by spaces, for callers whose words hold only session-name characters,
    /// which keeps the line short and free of control characters.
    pub(crate) fn from_plain_words(words: &[&str]) -> Self {
        Self(words.join(" "))
    }
}

impl AsRef<str> for TerminalCommandLine {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Error, Eq, PartialEq)]
pub enum TerminalCommandLineError {
    #[error("the command is blank")]
    Blank,
    #[error("the command exceeds {TERMINAL_COMMAND_LINE_BYTES_MAX} bytes")]
    TooLong,
    #[error("the command holds control characters such as newlines or tabs")]
    ControlCharacter,
}

/// What one request types into a pane, in order: its text, each key, then Enter when it
/// submits.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TerminalPaneInput {
    text: Option<TerminalInputText>,
    keys: Vec<TerminalInputKey>,
    submit: bool,
}

impl TerminalPaneInput {
    /// Accepts input that types something, with at most [`TERMINAL_INPUT_KEYS_MAX`] keys.
    ///
    /// # Errors
    ///
    /// Returns an error for input that types nothing or too many keys.
    pub fn try_new(
        text: Option<TerminalInputText>,
        keys: Vec<TerminalInputKey>,
        submit: bool,
    ) -> Result<Self, TerminalPaneInputError> {
        if keys.len() > TERMINAL_INPUT_KEYS_MAX {
            return Err(TerminalPaneInputError::TooManyKeys);
        }
        if text.is_none() && keys.is_empty() && !submit {
            return Err(TerminalPaneInputError::Empty);
        }
        Ok(Self { text, keys, submit })
    }

    /// Types `line` and submits it.
    #[must_use]
    pub fn command(line: TerminalCommandLine) -> Self {
        Self {
            text: Some(line.into()),
            keys: Vec::new(),
            submit: true,
        }
    }

    #[must_use]
    pub const fn text(&self) -> Option<&TerminalInputText> {
        self.text.as_ref()
    }

    #[must_use]
    pub fn keys(&self) -> &[TerminalInputKey] {
        &self.keys
    }

    #[must_use]
    pub const fn submit(&self) -> bool {
        self.submit
    }
}

#[derive(Debug, Error, Eq, PartialEq)]
pub enum TerminalPaneInputError {
    #[error("the input types nothing: give text, keys, or Enter")]
    Empty,
    #[error("the input types more than {TERMINAL_INPUT_KEYS_MAX} keys")]
    TooManyKeys,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(name: &str) -> Result<TerminalInputKey, TerminalInputKeyError> {
        name.parse()
    }

    #[test]
    fn keys_read_their_tmux_names_and_a_few_other_spellings_in_any_case() {
        for (name, canonical) in [
            ("Enter", "Enter"),
            ("enter", "Enter"),
            ("ESCAPE", "Escape"),
            ("Esc", "Escape"),
            ("BSpace", "BSpace"),
            ("backspace", "BSpace"),
            ("Up", "Up"),
            ("PPage", "PPage"),
            ("PageUp", "PPage"),
            ("PgDn", "NPage"),
            ("DC", "DC"),
            ("Delete", "DC"),
            ("f12", "F12"),
            ("BTab", "BTab"),
            ("btab", "BTab"),
            ("C-c", "C-c"),
            ("c-C", "C-c"),
            ("C-z", "C-z"),
        ] {
            assert_eq!(key(name).unwrap().to_string(), canonical, "{name}");
        }
        for unknown in [
            "", "C-", "C-cc", "C-1", "C-[", "M-x", "S-Tab", "F13", "Enterx", "c",
        ] {
            assert!(key(unknown).is_err(), "{unknown:?}");
        }
    }

    #[test]
    fn every_named_key_has_a_name_that_reads_back() {
        for named in TerminalNamedKey::ALL {
            let key = TerminalInputKey::Named(named);
            assert_eq!(key.to_string().parse::<TerminalInputKey>().unwrap(), key);
        }
    }

    #[test]
    fn text_is_bounded_and_types_only_tab_and_newline_among_controls() {
        assert!(TerminalInputText::try_new("ls -la\n\tdone".to_owned()).is_ok());
        assert!(TerminalInputText::try_new("é".repeat(TERMINAL_INPUT_TEXT_BYTES_MAX / 2)).is_ok());
        assert_eq!(
            TerminalInputText::try_new(String::new()),
            Err(TerminalInputTextError::Empty)
        );
        assert_eq!(
            TerminalInputText::try_new("x".repeat(TERMINAL_INPUT_TEXT_BYTES_MAX + 1)),
            Err(TerminalInputTextError::TooLong)
        );
        for control in ["\r", "\u{1b}[A", "a\u{0}b", "\u{7f}"] {
            assert_eq!(
                TerminalInputText::try_new(control.to_owned()),
                Err(TerminalInputTextError::ControlCharacter),
                "{control:?}"
            );
        }
    }

    #[test]
    fn command_lines_are_one_bounded_line_with_something_to_run() {
        assert!(TerminalCommandLine::try_new("cargo test -- --nocapture".to_owned()).is_ok());
        for (line, error) in [
            ("", TerminalCommandLineError::Blank),
            ("   ", TerminalCommandLineError::Blank),
            ("ls\nrm -rf x", TerminalCommandLineError::ControlCharacter),
            ("ls\tx", TerminalCommandLineError::ControlCharacter),
            ("ls\r", TerminalCommandLineError::ControlCharacter),
        ] {
            assert_eq!(
                TerminalCommandLine::try_new(line.to_owned()),
                Err(error),
                "{line:?}"
            );
        }
        assert_eq!(
            TerminalCommandLine::try_new("x".repeat(TERMINAL_COMMAND_LINE_BYTES_MAX + 1)),
            Err(TerminalCommandLineError::TooLong)
        );
    }

    #[test]
    fn input_types_something_with_a_bounded_number_of_keys() {
        let enter = key("Enter").unwrap();
        assert_eq!(
            TerminalPaneInput::try_new(None, Vec::new(), false),
            Err(TerminalPaneInputError::Empty)
        );
        assert!(TerminalPaneInput::try_new(None, Vec::new(), true).is_ok());
        assert!(
            TerminalPaneInput::try_new(None, vec![enter; TERMINAL_INPUT_KEYS_MAX], false).is_ok()
        );
        assert_eq!(
            TerminalPaneInput::try_new(None, vec![enter; TERMINAL_INPUT_KEYS_MAX + 1], false),
            Err(TerminalPaneInputError::TooManyKeys)
        );
        let command =
            TerminalPaneInput::command(TerminalCommandLine::try_new("make".to_owned()).unwrap());
        assert_eq!(command.text().map(AsRef::as_ref), Some("make"));
        assert_eq!(command.keys(), []);
        assert!(command.submit());
    }
}
