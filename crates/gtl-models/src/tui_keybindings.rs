//! Terminal UI key bindings from the `[tui_keybindings]` settings table.

mod chord;
#[cfg(test)]
mod tests;

use std::{collections::BTreeMap, fmt, ops::Index, str::FromStr};

pub use chord::{ParseTuiChordError, TuiChord, TuiKey, TuiModifier, TuiModifiers};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error as _};
use strum::VariantArray as _;

/// A terminal UI action, named in configuration by its `snake_case` form.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    strum::Display,
    strum::EnumString,
    strum::IntoStaticStr,
    strum::VariantArray,
    Serialize,
)]
#[strum(serialize_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum TuiKeybindingAction {
    MoveUp,
    MoveDown,
    MoveLeft,
    MoveRight,
    HalfPageUp,
    HalfPageDown,
    PageUp,
    PageDown,
    GoToStart,
    GoToEnd,
    PreviousHunk,
    NextHunk,
    PreviousFile,
    NextFile,
    PreviousProject,
    NextProject,
    SortFiles,
    Select,
    ShowDiff,
    ToggleCommitSearch,
    Search,
    NextMatch,
    PreviousMatch,
    ToggleWrap,
    ToggleFullContext,
    Refresh,
    Push,
    ConfirmPush,
    CancelPush,
    OpenProjects,
    OpenOverview,
    OpenSettings,
    FilterProjects,
    ToggleProjectScope,
    SortProjects,
    EditProject,
    ToggleProjectPaused,
    OpenConfigFile,
    ResetSettings,
    Help,
    Quit,
}

const ACTION_COUNT: usize = TuiKeybindingAction::VARIANTS.len();

impl TuiKeybindingAction {
    pub const ALL: &'static [Self] = Self::VARIANTS;

    const fn index(self) -> usize {
        self as usize
    }

    fn default_chords(self) -> TuiChords {
        use TuiKey::{Down, End, Enter, Escape, Home, Left, PageDown, PageUp, Right, Up};
        let character = TuiChord::character;
        let named = TuiChord::named;
        TuiChords(match self {
            Self::MoveUp => vec![character('k'), named(Up)],
            Self::MoveDown => vec![character('j'), named(Down)],
            Self::MoveLeft => vec![character('h'), named(Left)],
            Self::MoveRight => vec![character('l'), named(Right)],
            Self::HalfPageUp => vec![TuiChord::control('u')],
            Self::HalfPageDown => vec![TuiChord::control('d')],
            Self::PageUp => vec![character('b'), named(PageUp)],
            Self::PageDown => vec![character(' '), named(PageDown)],
            Self::GoToStart => vec![character('g'), named(Home)],
            Self::GoToEnd => vec![character('G'), named(End)],
            Self::PreviousHunk => vec![character('(')],
            Self::NextHunk => vec![character(')')],
            Self::PreviousFile => vec![character('{')],
            Self::NextFile => vec![character('}')],
            Self::PreviousProject => vec![character('[')],
            Self::NextProject => vec![character(']')],
            Self::SortFiles | Self::SortProjects => vec![character('s')],
            Self::Select => vec![named(Enter)],
            Self::ShowDiff | Self::OpenOverview => vec![character('D')],
            Self::ToggleCommitSearch => vec![character('H')],
            Self::ToggleProjectScope => vec![character('a')],
            Self::Search => vec![character('/')],
            Self::NextMatch => vec![character('n')],
            Self::PreviousMatch => vec![character('N')],
            Self::ToggleWrap => vec![character('w')],
            Self::ToggleFullContext => vec![character('c')],
            Self::Refresh => vec![character('r')],
            Self::Push => vec![character('p')],
            Self::ConfirmPush => vec![named(Enter), character('y'), character('Y')],
            Self::CancelPush => vec![
                named(Escape),
                character('n'),
                character('N'),
                character('q'),
            ],
            Self::OpenProjects => vec![character('P')],
            Self::OpenSettings => vec![character(',')],
            Self::FilterProjects => vec![character('f')],
            Self::EditProject | Self::OpenConfigFile => vec![character('e')],
            Self::ToggleProjectPaused => vec![character('z')],
            Self::ResetSettings => vec![character('X')],
            Self::Help => vec![character('?')],
            Self::Quit => vec![character('q'), named(Escape)],
        })
    }
}

/// Where the terminal UI routes keys; one chord may mean different actions in different scopes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, strum::Display)]
pub enum TuiKeybindingScope {
    #[strum(to_string = "projects")]
    Projects,
    #[strum(to_string = "settings")]
    Settings,
    #[strum(to_string = "overview")]
    Overview,
    #[strum(to_string = "diff")]
    Diff,
    #[strum(to_string = "help")]
    Help,
    #[strum(to_string = "confirmation dialog")]
    Dialog,
}

impl TuiKeybindingScope {
    pub const ALL: [Self; 6] = [
        Self::Diff,
        Self::Help,
        Self::Dialog,
        Self::Projects,
        Self::Settings,
        Self::Overview,
    ];

    #[must_use]
    pub const fn contains(self, action: TuiKeybindingAction) -> bool {
        match self {
            Self::Projects => projects_contains(action),
            Self::Settings => settings_contains(action),
            Self::Overview => overview_contains(action),
            Self::Diff => diff_contains(action),
            Self::Help => matches!(
                action,
                TuiKeybindingAction::MoveUp
                    | TuiKeybindingAction::MoveDown
                    | TuiKeybindingAction::PageUp
                    | TuiKeybindingAction::PageDown
                    | TuiKeybindingAction::Select
                    | TuiKeybindingAction::Help
                    | TuiKeybindingAction::Quit
            ),
            Self::Dialog => matches!(
                action,
                TuiKeybindingAction::ConfirmPush | TuiKeybindingAction::CancelPush
            ),
        }
    }

    fn action_pairs(
        self,
    ) -> impl Iterator<Item = (Self, TuiKeybindingAction, TuiKeybindingAction)> {
        self.actions().enumerate().flat_map(move |(index, first)| {
            self.actions()
                .skip(index + 1)
                .map(move |second| (self, first, second))
        })
    }

    fn actions(self) -> impl Iterator<Item = TuiKeybindingAction> {
        TuiKeybindingAction::VARIANTS
            .iter()
            .copied()
            .filter(move |action| self.contains(*action))
    }
}

const fn projects_contains(action: TuiKeybindingAction) -> bool {
    matches!(
        action,
        TuiKeybindingAction::MoveUp
            | TuiKeybindingAction::MoveDown
            | TuiKeybindingAction::HalfPageUp
            | TuiKeybindingAction::HalfPageDown
            | TuiKeybindingAction::PageUp
            | TuiKeybindingAction::PageDown
            | TuiKeybindingAction::GoToStart
            | TuiKeybindingAction::GoToEnd
            | TuiKeybindingAction::Select
            | TuiKeybindingAction::Refresh
            | TuiKeybindingAction::Push
            | TuiKeybindingAction::FilterProjects
            | TuiKeybindingAction::ToggleProjectScope
            | TuiKeybindingAction::SortProjects
            | TuiKeybindingAction::EditProject
            | TuiKeybindingAction::ToggleProjectPaused
            | TuiKeybindingAction::OpenProjects
            | TuiKeybindingAction::OpenOverview
            | TuiKeybindingAction::OpenSettings
            | TuiKeybindingAction::Help
            | TuiKeybindingAction::Quit
    )
}

const fn diff_contains(action: TuiKeybindingAction) -> bool {
    matches!(
        action,
        TuiKeybindingAction::MoveUp
            | TuiKeybindingAction::MoveDown
            | TuiKeybindingAction::MoveLeft
            | TuiKeybindingAction::MoveRight
            | TuiKeybindingAction::HalfPageUp
            | TuiKeybindingAction::HalfPageDown
            | TuiKeybindingAction::PageUp
            | TuiKeybindingAction::PageDown
            | TuiKeybindingAction::GoToStart
            | TuiKeybindingAction::GoToEnd
            | TuiKeybindingAction::PreviousHunk
            | TuiKeybindingAction::NextHunk
            | TuiKeybindingAction::PreviousFile
            | TuiKeybindingAction::NextFile
            | TuiKeybindingAction::PreviousProject
            | TuiKeybindingAction::NextProject
            | TuiKeybindingAction::Search
            | TuiKeybindingAction::NextMatch
            | TuiKeybindingAction::PreviousMatch
            | TuiKeybindingAction::ToggleWrap
            | TuiKeybindingAction::ToggleFullContext
            | TuiKeybindingAction::Refresh
            | TuiKeybindingAction::Push
            | TuiKeybindingAction::OpenProjects
            | TuiKeybindingAction::OpenOverview
            | TuiKeybindingAction::OpenSettings
            | TuiKeybindingAction::Help
            | TuiKeybindingAction::Quit
    )
}

const fn overview_contains(action: TuiKeybindingAction) -> bool {
    matches!(
        action,
        TuiKeybindingAction::MoveUp
            | TuiKeybindingAction::MoveDown
            | TuiKeybindingAction::MoveLeft
            | TuiKeybindingAction::MoveRight
            | TuiKeybindingAction::HalfPageUp
            | TuiKeybindingAction::HalfPageDown
            | TuiKeybindingAction::PageUp
            | TuiKeybindingAction::PageDown
            | TuiKeybindingAction::GoToStart
            | TuiKeybindingAction::GoToEnd
            | TuiKeybindingAction::PreviousProject
            | TuiKeybindingAction::NextProject
            | TuiKeybindingAction::SortFiles
            | TuiKeybindingAction::Select
            | TuiKeybindingAction::ShowDiff
            | TuiKeybindingAction::ToggleCommitSearch
            | TuiKeybindingAction::ToggleProjectScope
            | TuiKeybindingAction::Search
            | TuiKeybindingAction::Refresh
            | TuiKeybindingAction::Push
            | TuiKeybindingAction::OpenProjects
            | TuiKeybindingAction::OpenSettings
            | TuiKeybindingAction::Help
            | TuiKeybindingAction::Quit
    )
}

const fn settings_contains(action: TuiKeybindingAction) -> bool {
    matches!(
        action,
        TuiKeybindingAction::MoveUp
            | TuiKeybindingAction::MoveDown
            | TuiKeybindingAction::MoveLeft
            | TuiKeybindingAction::MoveRight
            | TuiKeybindingAction::PageUp
            | TuiKeybindingAction::PageDown
            | TuiKeybindingAction::GoToStart
            | TuiKeybindingAction::GoToEnd
            | TuiKeybindingAction::Select
            | TuiKeybindingAction::Refresh
            | TuiKeybindingAction::OpenConfigFile
            | TuiKeybindingAction::ResetSettings
            | TuiKeybindingAction::OpenProjects
            | TuiKeybindingAction::OpenOverview
            | TuiKeybindingAction::OpenSettings
            | TuiKeybindingAction::Help
            | TuiKeybindingAction::Quit
    )
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ParseTuiChordsError {
    #[error("`{chord}`: {reason}")]
    Chord {
        chord: String,
        reason: ParseTuiChordError,
    },
    #[error("lists more than {max} chords", max = TuiChords::COUNT_MAX)]
    TooMany,
}

/// The distinct chords bound to one action; an empty list leaves the action unbound.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TuiChords(Vec<TuiChord>);

impl TuiChords {
    pub const COUNT_MAX: usize = 8;
    const UNBOUND: &str = "none";

    /// Parses a list of chords, where an empty list or `none` unbinds the action.
    pub fn parse_all<'a>(
        raw: impl IntoIterator<Item = &'a str>,
    ) -> Result<Self, ParseTuiChordsError> {
        let mut chords = Vec::new();
        for raw in raw.into_iter().take(Self::COUNT_MAX + 1) {
            if raw.eq_ignore_ascii_case(Self::UNBOUND) {
                continue;
            }
            chords.push(
                raw.parse::<TuiChord>()
                    .map_err(|reason| ParseTuiChordsError::Chord {
                        chord: raw.to_owned(),
                        reason,
                    })?,
            );
        }
        Self::try_new(chords)
    }

    /// Keeps the first occurrence of each chord.
    pub fn try_new(chords: Vec<TuiChord>) -> Result<Self, ParseTuiChordsError> {
        if chords.len() > Self::COUNT_MAX {
            return Err(ParseTuiChordsError::TooMany);
        }
        let mut distinct = Vec::with_capacity(chords.len());
        for chord in chords {
            if !distinct.contains(&chord) {
                distinct.push(chord);
            }
        }
        Ok(Self(distinct))
    }

    #[must_use]
    pub fn first(&self) -> Option<TuiChord> {
        self.0.first().copied()
    }

    #[must_use]
    pub fn contains(&self, chord: TuiChord) -> bool {
        self.0.contains(&chord)
    }

    pub fn iter(&self) -> impl Iterator<Item = TuiChord> + '_ {
        self.0.iter().copied()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl FromStr for TuiChords {
    type Err = ParseTuiChordsError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        Self::parse_all([raw])
    }
}

impl fmt::Display for TuiChords {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, chord) in self.0.iter().enumerate() {
            if index > 0 {
                formatter.write_str(", ")?;
            }
            write!(formatter, "{chord}")?;
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum InvalidTuiKeybindings {
    #[error("`{first}` and `{second}` both bind `{chord}` in the {scope}")]
    Conflict {
        first: TuiKeybindingAction,
        second: TuiKeybindingAction,
        chord: TuiChord,
        scope: TuiKeybindingScope,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum IncompleteTuiKeybindings {
    #[error("terminal action `{0}` is listed more than once")]
    Repeated(TuiKeybindingAction),
    #[error("terminal action `{0}` is missing")]
    Missing(TuiKeybindingAction),
    #[error(transparent)]
    Invalid(#[from] InvalidTuiKeybindings),
}

/// Every terminal action's chords, with no chord bound to two actions that share a scope.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TuiKeybindings {
    bindings: [TuiChords; ACTION_COUNT],
}

impl TuiKeybindings {
    /// Replaces the default chords of each listed action and validates the complete table.
    pub fn try_from_overrides(
        overrides: impl IntoIterator<Item = (TuiKeybindingAction, TuiChords)>,
    ) -> Result<Self, InvalidTuiKeybindings> {
        let mut keybindings = Self::default();
        for (action, chords) in overrides {
            keybindings.bindings[action.index()] = chords;
        }
        keybindings.validate()?;
        Ok(keybindings)
    }

    /// Builds a table that lists every action exactly once, such as a transmitted snapshot.
    pub fn try_from_complete(
        entries: impl IntoIterator<Item = (TuiKeybindingAction, TuiChords)>,
    ) -> Result<Self, IncompleteTuiKeybindings> {
        let mut listed = [false; ACTION_COUNT];
        let mut overrides = Vec::with_capacity(ACTION_COUNT);
        for (action, chords) in entries {
            if std::mem::replace(&mut listed[action.index()], true) {
                return Err(IncompleteTuiKeybindings::Repeated(action));
            }
            overrides.push((action, chords));
        }
        if let Some(missing) = TuiKeybindingAction::VARIANTS
            .iter()
            .find(|action| !listed[action.index()])
        {
            return Err(IncompleteTuiKeybindings::Missing(*missing));
        }
        Ok(Self::try_from_overrides(overrides)?)
    }

    #[must_use]
    pub fn action(
        &self,
        scope: TuiKeybindingScope,
        chord: TuiChord,
    ) -> Option<TuiKeybindingAction> {
        scope.actions().find(|action| self[*action].contains(chord))
    }

    pub fn iter(&self) -> impl Iterator<Item = (TuiKeybindingAction, &TuiChords)> {
        TuiKeybindingAction::VARIANTS
            .iter()
            .map(|action| (*action, &self[*action]))
    }

    fn validate(&self) -> Result<(), InvalidTuiKeybindings> {
        let conflict = TuiKeybindingScope::ALL
            .into_iter()
            .flat_map(TuiKeybindingScope::action_pairs)
            .find_map(|(scope, first, second)| {
                self[first]
                    .iter()
                    .find(|chord| self[second].contains(*chord))
                    .map(|chord| InvalidTuiKeybindings::Conflict {
                        first,
                        second,
                        chord,
                        scope,
                    })
            });
        conflict.map_or(Ok(()), Err)
    }
}

impl Default for TuiKeybindings {
    fn default() -> Self {
        Self {
            bindings: std::array::from_fn(|index| {
                TuiKeybindingAction::VARIANTS[index].default_chords()
            }),
        }
    }
}

impl Index<TuiKeybindingAction> for TuiKeybindings {
    type Output = TuiChords;

    fn index(&self, action: TuiKeybindingAction) -> &Self::Output {
        &self.bindings[action.index()]
    }
}

impl Serialize for TuiKeybindings {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_map(
            self.iter()
                .map(|(action, chords)| (action, chords.iter().collect::<Vec<_>>())),
        )
    }
}

impl<'de> Deserialize<'de> for TuiKeybindings {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let entries = BTreeMap::<String, Vec<TuiChord>>::deserialize(deserializer)?;
        let mut complete = Vec::with_capacity(entries.len());
        for (name, chords) in entries {
            let action = name
                .parse::<TuiKeybindingAction>()
                .map_err(|_| D::Error::custom(format!("unknown terminal action `{name}`")))?;
            complete.push((
                action,
                TuiChords::try_new(chords).map_err(D::Error::custom)?,
            ));
        }
        Self::try_from_complete(complete).map_err(D::Error::custom)
    }
}
