//! Maps configurable key chords to browsing commands and navigation.
//!
//! Text fields, forms, and the inline editor keep fixed keys; Esc and Ctrl-c are never bindable.

use std::collections::HashMap;

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use pwf_client::key_bindings::KeyBindings;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Navigation {
    Up,
    Down,
    Left,
    Right,
    PageUp,
    PageDown,
    First,
    Last,
}

impl Navigation {
    /// Interprets the fixed arrow and paging keys of text-field surfaces.
    pub fn from_fixed_key(code: KeyCode) -> Option<Self> {
        Some(match code {
            KeyCode::Up => Self::Up,
            KeyCode::Down => Self::Down,
            KeyCode::Left => Self::Left,
            KeyCode::Right => Self::Right,
            KeyCode::PageUp => Self::PageUp,
            KeyCode::PageDown => Self::PageDown,
            KeyCode::Home => Self::First,
            KeyCode::End => Self::Last,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum KeyAction {
    Navigate(Navigation),
    Quit,
    Help,
    Message,
    Search,
    ToggleList,
    SearchMode,
    Status,
    Kind,
    Project,
    Refresh,
    NewTask,
    NewNote,
    Edit,
    Actions,
    Metadata,
    Priority,
    Effort,
    Complete,
    CompleteReport,
    Cancel,
    Backlog,
    Activate,
    Delete,
    ProposeGrouping,
    Mark,
    ClearMarks,
    Copy,
    Export,
}

struct ActionSpec {
    action: KeyAction,
    name: &'static str,
    description: &'static str,
    default_keys: &'static [&'static str],
}

const fn spec(
    action: KeyAction,
    name: &'static str,
    default_keys: &'static [&'static str],
    description: &'static str,
) -> ActionSpec {
    ActionSpec {
        action,
        name,
        description,
        default_keys,
    }
}

/// Every bindable action in guide order.
const ACTION_SPECS: &[ActionSpec] = &[
    spec(
        KeyAction::Navigate(Navigation::Up),
        "up",
        &["Up", "k", "f"],
        "Move up or scroll up",
    ),
    spec(
        KeyAction::Navigate(Navigation::Down),
        "down",
        &["Down", "j", "s"],
        "Move down or scroll down",
    ),
    spec(
        KeyAction::Navigate(Navigation::Left),
        "left",
        &["Left", "r"],
        "Collapse a folded row or select its parent, or leave compact details; choose left in pickers",
    ),
    spec(
        KeyAction::Navigate(Navigation::Right),
        "right",
        &["Right", "t"],
        "Expand a folded row, or open compact details; choose right in pickers and confirmations",
    ),
    spec(
        KeyAction::Navigate(Navigation::PageUp),
        "page_up",
        &["PageUp"],
        "Scroll the preview or a dialog up a page",
    ),
    spec(
        KeyAction::Navigate(Navigation::PageDown),
        "page_down",
        &["PageDown"],
        "Scroll the preview or a dialog down a page",
    ),
    spec(
        KeyAction::Navigate(Navigation::First),
        "first",
        &["Home"],
        "Go to the first record or line",
    ),
    spec(
        KeyAction::Navigate(Navigation::Last),
        "last",
        &["End"],
        "Go to the last record or line",
    ),
    spec(
        KeyAction::Edit,
        "edit",
        &["Enter"],
        "Edit the Markdown file inline in nvim",
    ),
    spec(KeyAction::Actions, "actions", &["o"], "Open task actions"),
    spec(
        KeyAction::ToggleList,
        "toggle_list",
        &["l"],
        "Hide or show the record list, remembered on this box; switch panes when compact",
    ),
    spec(
        KeyAction::Search,
        "search",
        &["/"],
        "Search; Enter keeps the query, Esc leaves search",
    ),
    spec(
        KeyAction::SearchMode,
        "search_mode",
        &["F"],
        "Toggle ID and saved-content search (Ctrl-g while searching)",
    ),
    spec(KeyAction::Project, "project", &["p"], "Choose a project"),
    spec(
        KeyAction::Status,
        "status",
        &["S"],
        "Cycle the status filter",
    ),
    spec(KeyAction::Kind, "kind", &["Tab"], "Cycle tasks and notes"),
    spec(
        KeyAction::Refresh,
        "refresh",
        &["R", "F5"],
        "Refresh saved contents and reconnect",
    ),
    spec(
        KeyAction::NewTask,
        "new_task",
        &["T"],
        "Create a task from the project template",
    ),
    spec(KeyAction::NewNote, "new_note", &["n"], "Create a note"),
    spec(
        KeyAction::Metadata,
        "metadata",
        &["m"],
        "Edit task title and metadata",
    ),
    spec(
        KeyAction::Priority,
        "priority",
        &["P"],
        "Change priority; or click it in the preview",
    ),
    spec(
        KeyAction::Effort,
        "effort",
        &["E"],
        "Change effort; or click it in the preview",
    ),
    spec(KeyAction::Complete, "complete", &["d"], "Complete quickly"),
    spec(
        KeyAction::CompleteReport,
        "complete_report",
        &["D"],
        "Complete with report and commits",
    ),
    spec(KeyAction::Cancel, "cancel", &["c"], "Cancel with report"),
    spec(KeyAction::Backlog, "backlog", &["b"], "Move to backlog"),
    spec(
        KeyAction::Activate,
        "activate",
        &["a"],
        "Activate or reopen",
    ),
    spec(KeyAction::Delete, "delete", &["Delete"], "Delete the task"),
    spec(
        KeyAction::ProposeGrouping,
        "propose_grouping",
        &["G"],
        "Propose groups and fold choices for a project, then review them",
    ),
    spec(KeyAction::Mark, "mark", &["Space"], "Mark a task reference"),
    spec(
        KeyAction::ClearMarks,
        "clear_marks",
        &["u"],
        "Clear marked references",
    ),
    spec(KeyAction::Copy, "copy", &["y"], "Copy [[ID]] references"),
    spec(
        KeyAction::Export,
        "export",
        &["x"],
        "Export [[ID]] references to a new file",
    ),
    spec(
        KeyAction::Message,
        "message",
        &["!"],
        "Read the full footer message; or click it",
    ),
    spec(KeyAction::Help, "help", &["?"], "Show this guide"),
    spec(
        KeyAction::Quit,
        "quit",
        &["q"],
        "Quit; running writes finish first (Ctrl-c always quits)",
    ),
];

/// One key with the modifiers that distinguish it; shifted characters carry their shift.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct Chord {
    code: KeyCode,
    modifiers: KeyModifiers,
}

impl Chord {
    fn new(code: KeyCode, modifiers: KeyModifiers) -> Self {
        let mut modifiers =
            modifiers.intersection(KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SHIFT);
        let code = match code {
            KeyCode::Char(character) => {
                modifiers.remove(KeyModifiers::SHIFT);
                if modifiers.contains(KeyModifiers::CONTROL) {
                    KeyCode::Char(character.to_ascii_lowercase())
                } else {
                    code
                }
            }
            KeyCode::BackTab => {
                modifiers.remove(KeyModifiers::SHIFT);
                code
            }
            _ => code,
        };
        Self { code, modifiers }
    }

    fn parse(raw: &str) -> Result<Self, String> {
        let mut modifiers = KeyModifiers::NONE;
        let mut rest = raw;
        while let Some((prefix, remainder)) = rest.split_once('-')
            && !remainder.is_empty()
        {
            match prefix.to_ascii_lowercase().as_str() {
                "ctrl" => modifiers.insert(KeyModifiers::CONTROL),
                "alt" => modifiers.insert(KeyModifiers::ALT),
                "shift" => modifiers.insert(KeyModifiers::SHIFT),
                _ => break,
            }
            rest = remainder;
        }
        let mut characters = rest.chars();
        let code = match (characters.next(), characters.next()) {
            (Some(character), None) if character.is_whitespace() || character.is_control() => {
                return Err("write whitespace keys by name, such as Space".into());
            }
            (Some(character), None) => {
                if modifiers.contains(KeyModifiers::SHIFT) {
                    return Err("write the shifted character itself, such as G".into());
                }
                KeyCode::Char(character)
            }
            _ => named_key(rest, modifiers)?,
        };
        let chord = Self::new(code, modifiers);
        match (chord.code, chord.modifiers) {
            (KeyCode::Char('c'), KeyModifiers::CONTROL) => {
                Err("Ctrl-c always quits and cannot be bound".into())
            }
            (KeyCode::Char(character @ ('i' | 'm' | '[' | 'h')), KeyModifiers::CONTROL) => Err(
                format!("terminals send Ctrl-{character} as another key; choose a different chord"),
            ),
            _ => Ok(chord),
        }
    }

    /// The compact spelling shown in hints and the guide.
    pub fn label(self) -> String {
        let key = match self.code {
            KeyCode::Up => "↑".into(),
            KeyCode::Down => "↓".into(),
            KeyCode::Left => "←".into(),
            KeyCode::Right => "→".into(),
            KeyCode::PageUp => "pgup".into(),
            KeyCode::PageDown => "pgdn".into(),
            KeyCode::Home => "home".into(),
            KeyCode::End => "end".into(),
            KeyCode::Enter => "enter".into(),
            KeyCode::Tab => "tab".into(),
            KeyCode::BackTab => "shift-tab".into(),
            KeyCode::Backspace => "backspace".into(),
            KeyCode::Delete => "del".into(),
            KeyCode::Insert => "ins".into(),
            KeyCode::F(number) => format!("F{number}"),
            KeyCode::Char(' ') => "space".into(),
            KeyCode::Char(character) => character.to_string(),
            code => format!("{code:?}").to_lowercase(),
        };
        let mut label = String::new();
        for (modifier, prefix) in [
            (KeyModifiers::CONTROL, "ctrl-"),
            (KeyModifiers::ALT, "alt-"),
            (KeyModifiers::SHIFT, "shift-"),
        ] {
            if self.modifiers.contains(modifier) {
                label.push_str(prefix);
            }
        }
        label + &key
    }

    /// The spelling for the compact footer, where Enter reads as `⏎`.
    pub fn label_compact(self) -> String {
        if self.code == KeyCode::Enter && self.modifiers.is_empty() {
            "⏎".into()
        } else {
            self.label()
        }
    }
}

impl From<KeyEvent> for Chord {
    fn from(key: KeyEvent) -> Self {
        Self::new(key.code, key.modifiers)
    }
}

impl From<Chord> for KeyEvent {
    fn from(chord: Chord) -> Self {
        Self::new(chord.code, chord.modifiers)
    }
}

fn named_key(name: &str, modifiers: KeyModifiers) -> Result<KeyCode, String> {
    let name = name.to_ascii_lowercase();
    Ok(match name.as_str() {
        "up" => KeyCode::Up,
        "down" => KeyCode::Down,
        "left" => KeyCode::Left,
        "right" => KeyCode::Right,
        "pageup" | "pgup" => KeyCode::PageUp,
        "pagedown" | "pgdn" => KeyCode::PageDown,
        "home" => KeyCode::Home,
        "end" => KeyCode::End,
        "enter" | "return" => KeyCode::Enter,
        "tab" if modifiers.contains(KeyModifiers::SHIFT) => KeyCode::BackTab,
        "tab" => KeyCode::Tab,
        "backspace" => KeyCode::Backspace,
        "delete" | "del" => KeyCode::Delete,
        "insert" | "ins" => KeyCode::Insert,
        "space" => KeyCode::Char(' '),
        "esc" | "escape" => return Err("Esc always returns and cannot be bound".into()),
        _ => match name.strip_prefix('f').map(str::parse::<u8>) {
            Some(Ok(number @ 1..=12)) => KeyCode::F(number),
            _ => return Err("unknown key name".into()),
        },
    })
}

#[derive(Debug, thiserror::Error)]
pub(super) enum KeymapError {
    #[error("unknown action `{action}`; actions are {}", action_names())]
    UnknownAction { action: String },
    #[error("`{action}` key {key:?}: {reason}")]
    InvalidKey {
        action: &'static str,
        key: String,
        reason: String,
    },
    #[error("`{key}` is bound to both `{first}` and `{second}`; rebind one of them")]
    Conflict {
        key: String,
        first: &'static str,
        second: &'static str,
    },
}

/// Parses one action's keys, rejecting any already claimed by another action.
fn claim_chords(
    action: &'static str,
    keys: &[String],
    owner_by_chord: &mut HashMap<Chord, &'static str>,
) -> Result<Vec<Chord>, KeymapError> {
    let mut chords = Vec::with_capacity(keys.len());
    for key in keys {
        let chord = Chord::parse(key).map_err(|reason| KeymapError::InvalidKey {
            action,
            key: key.clone(),
            reason,
        })?;
        let owner = *owner_by_chord.entry(chord).or_insert(action);
        if owner != action {
            return Err(KeymapError::Conflict {
                key: chord.label(),
                first: owner,
                second: action,
            });
        }
        if !chords.contains(&chord) {
            chords.push(chord);
        }
    }
    Ok(chords)
}

fn action_names() -> String {
    ACTION_SPECS
        .iter()
        .map(|spec| spec.name)
        .collect::<Vec<_>>()
        .join(", ")
}

/// The validated bindings that dispatch keys and label hints and the guide.
pub(super) struct Keymap {
    actions_by_chord: HashMap<Chord, KeyAction>,
    /// Chords per entry of `ACTION_SPECS`, in configured order.
    chords_by_spec: Vec<Vec<Chord>>,
}

impl Default for Keymap {
    /// A test proves that every default parses without conflicts.
    fn default() -> Self {
        Self::from_chords(
            ACTION_SPECS
                .iter()
                .map(|spec| {
                    spec.default_keys
                        .iter()
                        .filter_map(|key| Chord::parse(key).ok())
                        .collect()
                })
                .collect(),
        )
    }
}

impl Keymap {
    /// Listed actions replace their default keys; unlisted ones keep them.
    pub fn new(bindings: &KeyBindings) -> Result<Self, KeymapError> {
        if let Some(action) = bindings
            .keys_by_action
            .keys()
            .find(|action| !ACTION_SPECS.iter().any(|spec| spec.name == *action))
        {
            return Err(KeymapError::UnknownAction {
                action: action.clone(),
            });
        }
        let mut owner_by_chord: HashMap<Chord, &'static str> = HashMap::new();
        let mut chords_by_spec = Vec::with_capacity(ACTION_SPECS.len());
        for spec in ACTION_SPECS {
            let configured = bindings.keys_by_action.get(spec.name);
            let keys = configured.map_or_else(
                || {
                    spec.default_keys
                        .iter()
                        .map(|key| (*key).to_string())
                        .collect()
                },
                Clone::clone,
            );
            chords_by_spec.push(claim_chords(spec.name, &keys, &mut owner_by_chord)?);
        }
        Ok(Self::from_chords(chords_by_spec))
    }

    fn from_chords(chords_by_spec: Vec<Vec<Chord>>) -> Self {
        let actions_by_chord = ACTION_SPECS
            .iter()
            .zip(&chords_by_spec)
            .flat_map(|(spec, chords)| chords.iter().map(|chord| (*chord, spec.action)))
            .collect();
        Self {
            actions_by_chord,
            chords_by_spec,
        }
    }

    pub fn action(&self, key: KeyEvent) -> Option<KeyAction> {
        self.actions_by_chord.get(&Chord::from(key)).copied()
    }

    pub fn navigation(&self, key: KeyEvent) -> Option<Navigation> {
        match self.action(key)? {
            KeyAction::Navigate(navigation) => Some(navigation),
            _ => None,
        }
    }

    fn chords(&self, action: KeyAction) -> &[Chord] {
        ACTION_SPECS
            .iter()
            .position(|spec| spec.action == action)
            .map_or(&[], |index| &self.chords_by_spec[index])
    }

    /// The first key of an action, for hints; unbound actions have none.
    pub fn hint(&self, action: KeyAction) -> Option<String> {
        self.chord(action).map(Chord::label)
    }

    /// The first chord of an action, which its hint names and a tap on the hint sends.
    pub fn chord(&self, action: KeyAction) -> Option<Chord> {
        self.chords(action).first().copied()
    }

    /// One guide row per action: its keys, then what it does.
    pub fn guide_rows(&self) -> Vec<(String, &'static str)> {
        ACTION_SPECS
            .iter()
            .zip(&self.chords_by_spec)
            .map(|(spec, chords)| {
                let keys = if chords.is_empty() {
                    "(unbound)".to_string()
                } else {
                    chords
                        .iter()
                        .map(|chord| chord.label())
                        .collect::<Vec<_>>()
                        .join(" ")
                };
                (keys, spec.description)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    fn bindings(entries: &[(&str, &[&str])]) -> KeyBindings {
        KeyBindings {
            keys_by_action: entries
                .iter()
                .map(|(action, keys)| {
                    (
                        (*action).to_string(),
                        keys.iter().map(|key| (*key).to_string()).collect(),
                    )
                })
                .collect::<BTreeMap<_, _>>(),
        }
    }

    fn key(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
        KeyEvent::new(code, modifiers)
    }

    #[test]
    fn defaults_parse_without_conflicts() {
        let validated = Keymap::new(&KeyBindings::default()).unwrap();
        let defaults = Keymap::default();
        assert_eq!(validated.chords_by_spec, defaults.chords_by_spec);
        for (spec, chords) in ACTION_SPECS.iter().zip(&defaults.chords_by_spec) {
            assert_eq!(chords.len(), spec.default_keys.len(), "{}", spec.name);
        }
    }

    #[test]
    fn defaults_put_arrows_on_frst_and_keep_moved_commands_reachable() {
        let keymap = Keymap::default();
        let plain = |character| keymap.action(key(KeyCode::Char(character), KeyModifiers::NONE));
        for (character, navigation) in [
            ('f', Navigation::Up),
            ('r', Navigation::Left),
            ('s', Navigation::Down),
            ('t', Navigation::Right),
            ('k', Navigation::Up),
            ('j', Navigation::Down),
        ] {
            assert_eq!(plain(character), Some(KeyAction::Navigate(navigation)));
        }
        let shifted = |character| keymap.action(key(KeyCode::Char(character), KeyModifiers::SHIFT));
        assert_eq!(shifted('F'), Some(KeyAction::SearchMode));
        assert_eq!(shifted('R'), Some(KeyAction::Refresh));
        assert_eq!(shifted('S'), Some(KeyAction::Status));
        assert_eq!(shifted('T'), Some(KeyAction::NewTask));
        assert_eq!(shifted('G'), Some(KeyAction::ProposeGrouping));
        assert_eq!(
            keymap.action(key(KeyCode::F(5), KeyModifiers::NONE)),
            Some(KeyAction::Refresh)
        );
        assert_eq!(
            keymap.action(key(KeyCode::Char('P'), KeyModifiers::CONTROL)),
            None
        );
    }

    #[test]
    fn listed_actions_replace_their_defaults_and_conflicts_name_both_actions() {
        let keymap = Keymap::new(&bindings(&[
            ("up", &["ctrl-p", "Up"]),
            ("help", &[]),
            ("kind", &["shift-tab"]),
        ]))
        .unwrap();
        assert_eq!(
            keymap.navigation(key(KeyCode::Char('p'), KeyModifiers::CONTROL)),
            Some(Navigation::Up)
        );
        assert_eq!(
            keymap.action(key(KeyCode::Char('f'), KeyModifiers::NONE)),
            None
        );
        assert_eq!(
            keymap.action(key(KeyCode::Char('?'), KeyModifiers::SHIFT)),
            None
        );
        assert_eq!(
            keymap.action(key(KeyCode::BackTab, KeyModifiers::SHIFT)),
            Some(KeyAction::Kind)
        );
        assert_eq!(keymap.hint(KeyAction::Help), None);
        assert_eq!(
            keymap.hint(KeyAction::Navigate(Navigation::Up)).unwrap(),
            "ctrl-p"
        );

        let error = Keymap::new(&bindings(&[("up", &["q"])])).err().unwrap();
        assert_eq!(
            error.to_string(),
            "`q` is bound to both `up` and `quit`; rebind one of them"
        );
    }

    #[test]
    fn invalid_keys_and_actions_are_rejected_with_the_reason() {
        for (entries, reason) in [
            (&[("refresh", &["ctrl-c"][..])][..], "always quits"),
            (&[("refresh", &["Esc"][..])][..], "always returns"),
            (&[("refresh", &["shift-r"][..])][..], "shifted character"),
            (&[("refresh", &["ctrl-i"][..])][..], "another key"),
            (&[("refresh", &["Hyper"][..])][..], "unknown key name"),
            (&[("refresh", &[" "][..])][..], "by name"),
            (&[("jump", &["J"][..])][..], "unknown action `jump`"),
        ] {
            let error = Keymap::new(&bindings(entries)).err().unwrap().to_string();
            assert!(error.contains(reason), "{error}");
        }
    }
}
