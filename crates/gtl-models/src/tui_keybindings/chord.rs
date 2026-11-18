use std::{fmt, str::FromStr};

use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error as _};

const FUNCTION_KEY_MAX: u8 = 12;

/// A key a terminal reports without keyboard enhancement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TuiKey {
    /// A printable character, including Space; shifted characters such as `G` or `{` carry their
    /// shift.
    Character(char),
    Function(u8),
    Enter,
    Escape,
    Tab,
    BackTab,
    Backspace,
    Delete,
    Insert,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    PageUp,
    PageDown,
}

const NAMED_KEYS: [TuiKey; 16] = [
    TuiKey::Enter,
    TuiKey::Escape,
    TuiKey::Tab,
    TuiKey::BackTab,
    TuiKey::Backspace,
    TuiKey::Delete,
    TuiKey::Insert,
    TuiKey::Up,
    TuiKey::Down,
    TuiKey::Left,
    TuiKey::Right,
    TuiKey::Home,
    TuiKey::End,
    TuiKey::PageUp,
    TuiKey::PageDown,
    TuiKey::Character(' '),
];

impl TuiKey {
    fn parse(token: &str) -> Option<Self> {
        let mut characters = token.chars();
        if let (Some(character), None) = (characters.next(), characters.next()) {
            return Some(Self::Character(character));
        }
        if token.eq_ignore_ascii_case("escape") {
            return Some(Self::Escape);
        }
        NAMED_KEYS
            .into_iter()
            .find(|key| key.to_string().eq_ignore_ascii_case(token))
            .or_else(|| {
                token
                    .strip_prefix(['f', 'F'])
                    .and_then(|number| number.parse::<u8>().ok())
                    .map(Self::Function)
            })
    }
}

impl fmt::Display for TuiKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(match self {
            Self::Character(' ') => "Space",
            Self::Character(character) => return write!(formatter, "{character}"),
            Self::Function(number) => return write!(formatter, "F{number}"),
            Self::Enter => "Enter",
            Self::Escape => "Esc",
            Self::Tab => "Tab",
            Self::BackTab => "BackTab",
            Self::Backspace => "Backspace",
            Self::Delete => "Delete",
            Self::Insert => "Insert",
            Self::Up => "Up",
            Self::Down => "Down",
            Self::Left => "Left",
            Self::Right => "Right",
            Self::Home => "Home",
            Self::End => "End",
            Self::PageUp => "PageUp",
            Self::PageDown => "PageDown",
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum TuiModifier {
    Control = 1 << 0,
    Alt = 1 << 1,
    Shift = 1 << 2,
}

impl TuiModifier {
    const ALL: [Self; 3] = [Self::Control, Self::Alt, Self::Shift];

    const fn config_name(self) -> &'static str {
        match self {
            Self::Control => "ctrl",
            Self::Alt => "alt",
            Self::Shift => "shift",
        }
    }

    fn parse(token: &str) -> Option<Self> {
        if token.eq_ignore_ascii_case("control") {
            return Some(Self::Control);
        }
        Self::ALL
            .into_iter()
            .find(|modifier| token.eq_ignore_ascii_case(modifier.config_name()))
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct TuiModifiers(u8);

impl TuiModifiers {
    #[must_use]
    pub const fn contains(self, modifier: TuiModifier) -> bool {
        self.0 & modifier as u8 != 0
    }

    #[must_use]
    const fn with(self, modifier: TuiModifier) -> Self {
        Self(self.0 | modifier as u8)
    }

    #[must_use]
    const fn without(self, modifier: TuiModifier) -> Self {
        Self(self.0 & !(modifier as u8))
    }

    fn iter(self) -> impl Iterator<Item = TuiModifier> {
        TuiModifier::ALL
            .into_iter()
            .filter(move |modifier| self.contains(*modifier))
    }
}

impl FromIterator<TuiModifier> for TuiModifiers {
    fn from_iter<T: IntoIterator<Item = TuiModifier>>(modifiers: T) -> Self {
        modifiers.into_iter().fold(Self::default(), Self::with)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ParseTuiChordError {
    #[error("key chord must not be empty")]
    Empty,
    #[error("key chord contains an empty token")]
    EmptyToken,
    #[error("modifier `{modifier}` appears more than once")]
    DuplicateModifier { modifier: &'static str },
    #[error(
        "unsupported token `{token}`; use ctrl, alt, or shift plus one character, F1-F12, Enter, Esc, Tab, Backspace, Delete, Insert, Up, Down, Left, Right, Home, End, PageUp, PageDown, or Space"
    )]
    UnsupportedToken { token: String },
    #[error("control character {character:?} is not a key")]
    ControlCharacter { character: char },
    #[error(
        "shift cannot modify `{character}`; write the shifted character instead, such as `G` or `{{`"
    )]
    ShiftedCharacter { character: char },
    #[error("ctrl+c always quits")]
    ReservedQuit,
    #[error("terminals report `{chord}` as `{reported_as}`")]
    Indistinguishable {
        chord: String,
        reported_as: &'static str,
    },
    #[error(
        "terminals cannot report `{chord}`; combine ctrl only with a letter, Space, or a navigation key"
    )]
    Unreportable { chord: String },
}

/// One key with its modifiers, normalized to what a terminal without keyboard enhancement reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TuiChord {
    key: TuiKey,
    modifiers: TuiModifiers,
}

impl TuiChord {
    /// Folds shift into characters and Shift+Tab into `BackTab`, then rejects chords terminals
    /// cannot tell apart.
    pub fn new(key: TuiKey, modifiers: TuiModifiers) -> Result<Self, ParseTuiChordError> {
        let shifted = modifiers.contains(TuiModifier::Shift);
        let control = modifiers.contains(TuiModifier::Control);
        let chord = match key {
            TuiKey::Tab | TuiKey::BackTab if shifted || key == TuiKey::BackTab => Self {
                key: TuiKey::BackTab,
                modifiers: modifiers.without(TuiModifier::Shift),
            },
            TuiKey::Character(character) if character.is_control() => {
                return Err(ParseTuiChordError::ControlCharacter { character });
            }
            TuiKey::Character(character) if shifted => {
                return Err(ParseTuiChordError::ShiftedCharacter { character });
            }
            TuiKey::Character(character) if control && character.is_ascii_alphabetic() => Self {
                key: TuiKey::Character(character.to_ascii_lowercase()),
                modifiers,
            },
            TuiKey::Function(number) if !(1..=FUNCTION_KEY_MAX).contains(&number) => {
                return Err(ParseTuiChordError::UnsupportedToken {
                    token: key.to_string(),
                });
            }
            _ => Self { key, modifiers },
        };
        chord.reportable()
    }

    const fn plain(key: TuiKey) -> Self {
        Self {
            key,
            modifiers: TuiModifiers(0),
        }
    }

    pub(super) const fn character(character: char) -> Self {
        Self::plain(TuiKey::Character(character))
    }

    pub(super) const fn named(key: TuiKey) -> Self {
        Self::plain(key)
    }

    pub(super) const fn control(letter: char) -> Self {
        Self {
            key: TuiKey::Character(letter),
            modifiers: TuiModifiers(TuiModifier::Control as u8),
        }
    }

    #[must_use]
    pub const fn key(self) -> TuiKey {
        self.key
    }

    #[must_use]
    pub const fn modifiers(self) -> TuiModifiers {
        self.modifiers
    }

    fn reportable(self) -> Result<Self, ParseTuiChordError> {
        let control = self.modifiers.contains(TuiModifier::Control);
        let shifted = self.modifiers.contains(TuiModifier::Shift);
        let reported_as = match self.key {
            TuiKey::Character('c') if control => return Err(ParseTuiChordError::ReservedQuit),
            TuiKey::Character('i') | TuiKey::Tab if control => Some("Tab"),
            TuiKey::Character('m') | TuiKey::Enter if control => Some("Enter"),
            TuiKey::Character('h') if control => Some("Backspace"),
            TuiKey::Backspace if control => Some("ctrl+h"),
            TuiKey::Escape if control => Some("Esc"),
            TuiKey::Enter if shifted => Some("Enter"),
            TuiKey::Escape if shifted => Some("Esc"),
            TuiKey::Backspace if shifted => Some("Backspace"),
            TuiKey::BackTab if control => {
                return Err(ParseTuiChordError::Unreportable {
                    chord: self.to_string(),
                });
            }
            TuiKey::Character(character)
                if control && !character.is_ascii_lowercase() && character != ' ' =>
            {
                return Err(ParseTuiChordError::Unreportable {
                    chord: self.to_string(),
                });
            }
            _ => None,
        };
        match reported_as {
            Some(reported_as) => Err(ParseTuiChordError::Indistinguishable {
                chord: self.to_string(),
                reported_as,
            }),
            None => Ok(self),
        }
    }
}

impl FromStr for TuiChord {
    type Err = ParseTuiChordError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        if raw.is_empty() {
            return Err(ParseTuiChordError::Empty);
        }
        let (modifier_tokens, key_token) = match raw.strip_suffix("++") {
            Some(prefix) => (Some(prefix), "+"),
            None => match raw.rsplit_once('+').filter(|_| raw != "+") {
                Some((prefix, key)) => (Some(prefix), key),
                None => (None, raw),
            },
        };
        let mut modifiers = TuiModifiers::default();
        for token in modifier_tokens
            .into_iter()
            .flat_map(|tokens| tokens.split('+'))
        {
            if token.is_empty() {
                return Err(ParseTuiChordError::EmptyToken);
            }
            let modifier =
                TuiModifier::parse(token).ok_or_else(|| ParseTuiChordError::UnsupportedToken {
                    token: token.to_owned(),
                })?;
            if modifiers.contains(modifier) {
                return Err(ParseTuiChordError::DuplicateModifier {
                    modifier: modifier.config_name(),
                });
            }
            modifiers = modifiers.with(modifier);
        }
        if key_token.is_empty() {
            return Err(ParseTuiChordError::EmptyToken);
        }
        let key = TuiKey::parse(key_token).ok_or_else(|| ParseTuiChordError::UnsupportedToken {
            token: key_token.to_owned(),
        })?;
        Self::new(key, modifiers)
    }
}

impl fmt::Display for TuiChord {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        for modifier in self.modifiers.iter() {
            write!(formatter, "{}+", modifier.config_name())?;
        }
        match self.key {
            TuiKey::BackTab => formatter.write_str("shift+Tab"),
            key => write!(formatter, "{key}"),
        }
    }
}

impl Serialize for TuiChord {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for TuiChord {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer)?
            .parse()
            .map_err(D::Error::custom)
    }
}
