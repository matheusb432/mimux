use std::{fmt, path::Path};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use mimux_client::local_server::gui_settings::ConfigurationKey;

use crate::{config::GuiSettingsKeys, error::Error};

/// The key table's place in Mimux's configuration, for errors that no configured table names.
const CONFIG_TABLE: [&str; 3] = ["gui", "settings", "keys"];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Screen {
    Tabs,
    Sessions,
    Profiles,
    ProfileProjects,
    Appearance,
    Shaders,
    Usage,
    Pet,
    Ask,
    ConfirmKill,
    Disconnected,
}

impl Screen {
    const ALL: [Self; 11] = [
        Self::Tabs,
        Self::Sessions,
        Self::Profiles,
        Self::ProfileProjects,
        Self::Appearance,
        Self::Shaders,
        Self::Usage,
        Self::Pet,
        Self::Ask,
        Self::ConfirmKill,
        Self::Disconnected,
    ];
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum PickerCommand {
    Quit,
    Cancel,
    NextSection,
    PreviousSection,
    ShowSessions,
    ShowProfiles,
    ShowAppearance,
    ShowUsage,
    ShowPet,
    ShowAsk,
    Up,
    Down,
    Left,
    Right,
    First,
    Last,
    MoveUp,
    MoveDown,
    Activate,
    Toggle,
    EditProjects,
    CloseSession,
    KillSession,
    Confirm,
    Reset,
    Save,
    Revert,
    Refresh,
    OpenDesktop,
}

impl PickerCommand {
    const ALL: [Self; 29] = [
        Self::Quit,
        Self::Cancel,
        Self::NextSection,
        Self::PreviousSection,
        Self::ShowSessions,
        Self::ShowProfiles,
        Self::ShowAppearance,
        Self::ShowUsage,
        Self::ShowPet,
        Self::ShowAsk,
        Self::Up,
        Self::Down,
        Self::Left,
        Self::Right,
        Self::First,
        Self::Last,
        Self::MoveUp,
        Self::MoveDown,
        Self::Activate,
        Self::Toggle,
        Self::EditProjects,
        Self::CloseSession,
        Self::KillSession,
        Self::Confirm,
        Self::Reset,
        Self::Save,
        Self::Revert,
        Self::Refresh,
        Self::OpenDesktop,
    ];

    const fn config_name(self) -> &'static str {
        match self {
            Self::Quit => "quit",
            Self::Cancel => "cancel",
            Self::NextSection => "next-section",
            Self::PreviousSection => "previous-section",
            Self::ShowSessions => "sessions",
            Self::ShowProfiles => "profiles",
            Self::ShowAppearance => "appearance",
            Self::ShowUsage => "usage",
            Self::ShowPet => "pet",
            Self::ShowAsk => "ask",
            Self::Up => "up",
            Self::Down => "down",
            Self::Left => "left",
            Self::Right => "right",
            Self::First => "first",
            Self::Last => "last",
            Self::MoveUp => "move-up",
            Self::MoveDown => "move-down",
            Self::Activate => "activate",
            Self::Toggle => "toggle",
            Self::EditProjects => "projects",
            Self::CloseSession => "close-session",
            Self::KillSession => "kill-session",
            Self::Confirm => "confirm",
            Self::Reset => "reset",
            Self::Save => "save",
            Self::Revert => "revert",
            Self::Refresh => "refresh",
            Self::OpenDesktop => "open-desktop",
        }
    }

    fn default_keys(self) -> Vec<KeyChord> {
        fn plain(code: KeyCode) -> KeyChord {
            KeyChord {
                code,
                modifiers: KeyModifiers::NONE,
            }
        }
        fn character(character: char) -> KeyChord {
            plain(KeyCode::Char(character))
        }
        fn control(character: char) -> KeyChord {
            KeyChord {
                code: KeyCode::Char(character),
                modifiers: KeyModifiers::CONTROL,
            }
        }
        fn shift(code: KeyCode) -> KeyChord {
            KeyChord {
                code,
                modifiers: KeyModifiers::SHIFT,
            }
        }
        match self {
            Self::Quit => vec![character('q')],
            Self::Cancel => vec![plain(KeyCode::Esc)],
            Self::NextSection => vec![plain(KeyCode::Tab)],
            Self::PreviousSection => vec![plain(KeyCode::BackTab)],
            Self::ShowSessions => vec![character('1')],
            Self::ShowProfiles => vec![character('2')],
            Self::ShowAppearance => vec![character('3')],
            Self::ShowUsage => vec![character('4')],
            Self::ShowPet => vec![character('5')],
            Self::ShowAsk => vec![character('6')],
            Self::Up => vec![plain(KeyCode::Up), character('k')],
            Self::Down => vec![plain(KeyCode::Down), character('j')],
            Self::Left => vec![plain(KeyCode::Left), character('h')],
            Self::Right => vec![plain(KeyCode::Right), character('l')],
            Self::First => vec![plain(KeyCode::Home), character('g')],
            Self::Last => vec![plain(KeyCode::End), character('G')],
            Self::MoveUp => vec![shift(KeyCode::Up)],
            Self::MoveDown => vec![shift(KeyCode::Down)],
            Self::Activate => vec![plain(KeyCode::Enter)],
            Self::Toggle => vec![character(' ')],
            Self::EditProjects => vec![character('p'), plain(KeyCode::Right)],
            Self::CloseSession => vec![plain(KeyCode::Delete), character('x')],
            Self::KillSession => vec![control('k')],
            Self::Confirm => vec![plain(KeyCode::Enter), character('y')],
            Self::Reset => vec![plain(KeyCode::Backspace), plain(KeyCode::Delete)],
            Self::Save => vec![control('s')],
            Self::Revert => vec![character('r')],
            Self::Refresh => vec![plain(KeyCode::F(5))],
            Self::OpenDesktop => vec![character('o')],
        }
    }

    const fn is_offered_on(self, screen: Screen) -> bool {
        let section_navigation = matches!(
            self,
            Self::Quit
                | Self::Cancel
                | Self::NextSection
                | Self::PreviousSection
                | Self::ShowSessions
                | Self::ShowProfiles
                | Self::ShowAppearance
                | Self::ShowUsage
                | Self::ShowPet
                | Self::ShowAsk
                | Self::Refresh
        );
        let list_navigation = section_navigation
            || matches!(
                self,
                Self::Up | Self::Down | Self::First | Self::Last | Self::Activate
            );
        match screen {
            Screen::Tabs => {
                section_navigation
                    || matches!(self, Self::Left | Self::Right | Self::Down | Self::Activate)
            }
            Screen::Sessions => {
                list_navigation
                    || matches!(
                        self,
                        Self::Left | Self::Right | Self::CloseSession | Self::KillSession
                    )
            }
            Screen::Profiles => {
                list_navigation || matches!(self, Self::EditProjects | Self::Toggle)
            }
            Screen::ProfileProjects => matches!(
                self,
                Self::Cancel
                    | Self::Up
                    | Self::Down
                    | Self::First
                    | Self::Last
                    | Self::MoveUp
                    | Self::MoveDown
                    | Self::Activate
                    | Self::Save
            ),
            Screen::Appearance => {
                list_navigation
                    || matches!(
                        self,
                        Self::Left | Self::Right | Self::Reset | Self::Save | Self::Revert
                    )
            }
            Screen::Usage | Screen::Pet | Screen::Ask => {
                list_navigation || matches!(self, Self::Left | Self::Right)
            }
            Screen::Shaders => matches!(
                self,
                Self::Cancel
                    | Self::Up
                    | Self::Down
                    | Self::Left
                    | Self::Right
                    | Self::First
                    | Self::Last
                    | Self::Activate
                    | Self::Toggle
                    | Self::Save
            ),
            Screen::ConfirmKill => matches!(self, Self::Cancel | Self::Confirm),
            Screen::Disconnected => matches!(
                self,
                Self::Quit | Self::Cancel | Self::Refresh | Self::OpenDesktop
            ),
        }
    }

    fn from_config_name(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|command| command.config_name() == name)
    }
}

/// A key and its Ctrl and Alt modifiers. Shift is folded into the character or `BackTab` so a
/// chord matches however the terminal reports it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct KeyChord {
    code: KeyCode,
    modifiers: KeyModifiers,
}

impl KeyChord {
    fn new(code: KeyCode, modifiers: KeyModifiers) -> Self {
        let modifiers =
            modifiers & (KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SHIFT);
        let shifted = modifiers.contains(KeyModifiers::SHIFT);
        let code = match code {
            KeyCode::Char(character) if shifted => KeyCode::Char(uppercase(character)),
            KeyCode::Tab if shifted => KeyCode::BackTab,
            other => other,
        };
        let modifiers = match code {
            KeyCode::Char(_) | KeyCode::BackTab => modifiers - KeyModifiers::SHIFT,
            _ => modifiers,
        };
        Self { code, modifiers }
    }

    /// Whether the session search takes this key as typing rather than as a command.
    pub(super) fn types_text(self) -> bool {
        matches!(self.code, KeyCode::Char(_) | KeyCode::Backspace)
            && !self
                .modifiers
                .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
    }

    pub(super) fn keycap(self) -> String {
        match self.code {
            KeyCode::Enter if self.modifiers.is_empty() => "↵".to_owned(),
            KeyCode::Esc if self.modifiers.is_empty() => "esc".to_owned(),
            _ => self.to_string(),
        }
    }

    fn parse(text: &str) -> Option<Self> {
        let (modifier_names, key_name) = match text.strip_suffix('+') {
            Some(prefix) if prefix.is_empty() || prefix.ends_with('+') => (prefix, "+"),
            _ => text.rsplit_once('+').unwrap_or(("", text)),
        };
        let mut modifiers = KeyModifiers::NONE;
        for name in modifier_names.split('+').filter(|name| !name.is_empty()) {
            modifiers |= match name.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => KeyModifiers::CONTROL,
                "alt" => KeyModifiers::ALT,
                "shift" => KeyModifiers::SHIFT,
                _ => return None,
            };
        }
        let mut characters = key_name.chars();
        let code = match (characters.next(), characters.next()) {
            (Some(character), None) => KeyCode::Char(character),
            _ => named_key(&key_name.to_ascii_lowercase())?,
        };
        Some(Self::new(code, modifiers))
    }
}

impl From<KeyEvent> for KeyChord {
    fn from(event: KeyEvent) -> Self {
        Self::new(event.code, event.modifiers)
    }
}

impl fmt::Display for KeyChord {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.modifiers.contains(KeyModifiers::CONTROL) {
            formatter.write_str("Ctrl+")?;
        }
        if self.modifiers.contains(KeyModifiers::ALT) {
            formatter.write_str("Alt+")?;
        }
        if self.modifiers.contains(KeyModifiers::SHIFT) {
            formatter.write_str("Shift+")?;
        }
        match self.code {
            KeyCode::Char(' ') => formatter.write_str("Space"),
            KeyCode::Char(character) if self.modifiers.is_empty() => {
                write!(formatter, "{character}")
            }
            KeyCode::Char(character) if character.is_uppercase() => {
                write!(formatter, "Shift+{character}")
            }
            KeyCode::Char(character) => write!(formatter, "{}", uppercase(character)),
            KeyCode::F(number) => write!(formatter, "F{number}"),
            KeyCode::BackTab => formatter.write_str("Shift+Tab"),
            KeyCode::Enter => formatter.write_str("Enter"),
            KeyCode::Esc => formatter.write_str("Esc"),
            KeyCode::Tab => formatter.write_str("Tab"),
            KeyCode::Backspace => formatter.write_str("Backspace"),
            KeyCode::Delete => formatter.write_str("Del"),
            KeyCode::Insert => formatter.write_str("Ins"),
            KeyCode::Home => formatter.write_str("Home"),
            KeyCode::End => formatter.write_str("End"),
            KeyCode::PageUp => formatter.write_str("PgUp"),
            KeyCode::PageDown => formatter.write_str("PgDn"),
            KeyCode::Up => formatter.write_str("↑"),
            KeyCode::Down => formatter.write_str("↓"),
            KeyCode::Left => formatter.write_str("←"),
            KeyCode::Right => formatter.write_str("→"),
            other => write!(formatter, "{other:?}"),
        }
    }
}

fn uppercase(character: char) -> char {
    let mut uppercase = character.to_uppercase();
    match (uppercase.next(), uppercase.next()) {
        (Some(single), None) => single,
        _ => character,
    }
}

fn named_key(name: &str) -> Option<KeyCode> {
    Some(match name {
        "enter" | "return" => KeyCode::Enter,
        "esc" | "escape" => KeyCode::Esc,
        "tab" => KeyCode::Tab,
        "space" => KeyCode::Char(' '),
        "plus" => KeyCode::Char('+'),
        "backspace" => KeyCode::Backspace,
        "delete" | "del" => KeyCode::Delete,
        "insert" | "ins" => KeyCode::Insert,
        "home" => KeyCode::Home,
        "end" => KeyCode::End,
        "pageup" | "pgup" => KeyCode::PageUp,
        "pagedown" | "pgdn" => KeyCode::PageDown,
        "up" => KeyCode::Up,
        "down" => KeyCode::Down,
        "left" => KeyCode::Left,
        "right" => KeyCode::Right,
        function => {
            let number = function.strip_prefix('f')?.parse().ok()?;
            if !(1..=24).contains(&number) {
                return None;
            }
            KeyCode::F(number)
        }
    })
}

/// Picker key bindings in which no key reaches two commands offered on the same screen.
pub(in crate::gui) struct Keymap {
    keys_by_command: [Vec<KeyChord>; PickerCommand::ALL.len()],
}

impl Keymap {
    /// Applies the configuration's `gui.settings.keys` overrides; each listed command replaces
    /// its default keys.
    pub(in crate::gui) fn from_config(
        overrides: Option<&GuiSettingsKeys<'_>>,
        config: &Path,
    ) -> Result<Self, Error> {
        let invalid = |message: String| {
            Error::InvalidInvocation(format!("{message} in `{}`", config.display()))
        };
        let table_key = overrides.map_or_else(
            || ConfigurationKey::from_names(&CONFIG_TABLE),
            |overrides| overrides.key.clone(),
        );
        let mut keys_by_command = PickerCommand::ALL.map(PickerCommand::default_keys);
        for (name, value) in overrides
            .into_iter()
            .flat_map(|overrides| overrides.table.iter())
        {
            let key = table_key.child(name);
            let command = PickerCommand::from_config_name(name).ok_or_else(|| {
                let names = PickerCommand::ALL
                    .map(PickerCommand::config_name)
                    .join(", ");
                invalid(format!(
                    "`{key}` is not a picker command; use one of {names}"
                ))
            })?;
            keys_by_command[command as usize] = parse_keys(&key, value).map_err(invalid)?;
        }
        let keymap = Self { keys_by_command };
        if let Some((key, first, second)) = keymap.first_conflict() {
            return Err(invalid(format!(
                "`{table_key}` binds {key} to both `{}` and `{}`",
                first.config_name(),
                second.config_name()
            )));
        }
        Ok(keymap)
    }

    pub(super) fn command(&self, key: KeyEvent, screen: Screen) -> Option<PickerCommand> {
        let chord = KeyChord::from(key);
        PickerCommand::ALL
            .into_iter()
            .find(|command| command.is_offered_on(screen) && self.keys(*command).contains(&chord))
    }

    pub(super) fn keys(&self, command: PickerCommand) -> &[KeyChord] {
        &self.keys_by_command[command as usize]
    }

    fn first_conflict(&self) -> Option<(KeyChord, PickerCommand, PickerCommand)> {
        Screen::ALL.into_iter().find_map(|screen| {
            let offered: Vec<_> = PickerCommand::ALL
                .into_iter()
                .filter(|command| command.is_offered_on(screen))
                .collect();
            offered.iter().enumerate().find_map(|(index, first)| {
                offered[index + 1..]
                    .iter()
                    .find_map(|second| self.shared_key(*first, *second))
                    .map(|(key, second)| (key, *first, second))
            })
        })
    }

    fn shared_key(
        &self,
        first: PickerCommand,
        second: PickerCommand,
    ) -> Option<(KeyChord, PickerCommand)> {
        self.keys(first)
            .iter()
            .find(|key| self.keys(second).contains(key))
            .map(|key| (*key, second))
    }
}

/// Reads the keys `value` binds, naming its configuration `key` in errors.
fn parse_keys(key: &ConfigurationKey, value: &toml_edit::Item) -> Result<Vec<KeyChord>, String> {
    let texts = match (value.as_str(), value.as_array()) {
        (Some(text), _) => vec![text],
        (None, Some(array)) => array
            .iter()
            .map(toml_edit::Value::as_str)
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| format!("`{key}` must list key strings"))?,
        (None, None) => {
            return Err(format!(
                "`{key}` must be a key such as \"ctrl+s\" or a list of keys"
            ));
        }
    };
    texts
        .into_iter()
        .map(|text| {
            KeyChord::parse(text).ok_or_else(|| format!("`{key}` names unknown key \"{text}\""))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use toml_edit::DocumentMut;

    use super::*;

    fn keymap(toml: &str) -> Result<Keymap, Error> {
        keymap_at(&CONFIG_TABLE, toml)
    }

    /// The keymap of the `[keys]` table in `toml`, as if the configuration set it at `key`.
    fn keymap_at(key: &[&str], toml: &str) -> Result<Keymap, Error> {
        let document: DocumentMut = toml.parse().unwrap();
        let overrides = document
            .as_table()
            .get("keys")
            .and_then(|keys| keys.as_table_like())
            .map(|table| GuiSettingsKeys {
                key: ConfigurationKey::from_names(key),
                table,
            });
        Keymap::from_config(overrides.as_ref(), Path::new("config.toml"))
    }

    fn press(code: KeyCode, modifiers: KeyModifiers) -> KeyEvent {
        KeyEvent::new(code, modifiers)
    }

    #[test]
    fn defaults_resolve_context_dependent_keys_per_screen() {
        let keymap = keymap("").unwrap();
        let delete = press(KeyCode::Delete, KeyModifiers::NONE);

        assert_eq!(
            keymap.command(delete, Screen::Sessions),
            Some(PickerCommand::CloseSession)
        );
        assert_eq!(
            keymap.command(delete, Screen::Appearance),
            Some(PickerCommand::Reset)
        );
        assert_eq!(keymap.command(delete, Screen::Profiles), None);
        assert_eq!(
            keymap.command(
                press(KeyCode::Char('o'), KeyModifiers::NONE),
                Screen::Disconnected
            ),
            Some(PickerCommand::OpenDesktop)
        );
        assert_eq!(
            keymap.command(
                press(KeyCode::Char('2'), KeyModifiers::NONE),
                Screen::Disconnected
            ),
            None
        );
        let kill = press(KeyCode::Char('k'), KeyModifiers::CONTROL);
        assert_eq!(
            keymap.command(kill, Screen::Sessions),
            Some(PickerCommand::KillSession)
        );
        assert_eq!(keymap.command(kill, Screen::Profiles), None);
        let enter = press(KeyCode::Enter, KeyModifiers::NONE);
        assert_eq!(
            keymap.command(enter, Screen::ConfirmKill),
            Some(PickerCommand::Confirm)
        );
        assert_eq!(
            keymap.command(enter, Screen::Tabs),
            Some(PickerCommand::Activate)
        );
        assert_eq!(
            keymap.command(press(KeyCode::Left, KeyModifiers::NONE), Screen::Tabs),
            Some(PickerCommand::Left)
        );
        assert_eq!(
            keymap.command(
                press(KeyCode::Char('q'), KeyModifiers::NONE),
                Screen::ConfirmKill
            ),
            None
        );
    }

    #[test]
    fn profiles_open_their_projects_and_shifted_arrows_reorder_them() {
        let keymap = keymap("").unwrap();
        for code in [KeyCode::Char('p'), KeyCode::Right] {
            assert_eq!(
                keymap.command(press(code, KeyModifiers::NONE), Screen::Profiles),
                Some(PickerCommand::EditProjects)
            );
        }
        for (code, modifiers, command) in [
            (KeyCode::Up, KeyModifiers::SHIFT, PickerCommand::MoveUp),
            (KeyCode::Down, KeyModifiers::SHIFT, PickerCommand::MoveDown),
            (KeyCode::Up, KeyModifiers::NONE, PickerCommand::Up),
            (KeyCode::Enter, KeyModifiers::NONE, PickerCommand::Activate),
        ] {
            assert_eq!(
                keymap.command(press(code, modifiers), Screen::ProfileProjects),
                Some(command)
            );
        }
        assert_eq!(
            keymap.command(
                press(KeyCode::Right, KeyModifiers::NONE),
                Screen::ProfileProjects
            ),
            None
        );
    }

    #[test]
    fn only_unmodified_characters_and_backspace_type_into_the_search() {
        for (code, modifiers, types) in [
            (KeyCode::Char('q'), KeyModifiers::NONE, true),
            (KeyCode::Char('G'), KeyModifiers::SHIFT, true),
            (KeyCode::Backspace, KeyModifiers::NONE, true),
            (KeyCode::Char('k'), KeyModifiers::CONTROL, false),
            (KeyCode::Char('x'), KeyModifiers::ALT, false),
            (KeyCode::Enter, KeyModifiers::NONE, false),
            (KeyCode::Delete, KeyModifiers::NONE, false),
        ] {
            assert_eq!(
                KeyChord::new(code, modifiers).types_text(),
                types,
                "{code:?} {modifiers:?}"
            );
        }
    }

    #[test]
    fn chords_match_however_the_terminal_reports_shift() {
        let keymap = keymap("").unwrap();

        for (code, modifiers) in [
            (KeyCode::Char('G'), KeyModifiers::SHIFT),
            (KeyCode::Char('G'), KeyModifiers::NONE),
            (KeyCode::Char('g'), KeyModifiers::SHIFT),
        ] {
            assert_eq!(
                keymap.command(press(code, modifiers), Screen::Profiles),
                Some(PickerCommand::Last)
            );
        }
        for (code, modifiers) in [
            (KeyCode::BackTab, KeyModifiers::SHIFT),
            (KeyCode::Tab, KeyModifiers::SHIFT),
        ] {
            assert_eq!(
                keymap.command(press(code, modifiers), Screen::Sessions),
                Some(PickerCommand::PreviousSection)
            );
        }
        assert_eq!(
            keymap.command(
                press(
                    KeyCode::Char('s'),
                    KeyModifiers::CONTROL | KeyModifiers::SUPER
                ),
                Screen::Appearance
            ),
            Some(PickerCommand::Save)
        );
    }

    #[test]
    fn overrides_replace_defaults_and_accept_named_keys() {
        let keymap = keymap(
            "[keys]\nsave = [\"ctrl+shift+w\", \"F2\"]\nquit = \"ctrl+q\"\nright = \"++\"\nleft = \"alt+minus\"\n",
        );
        assert!(keymap.is_err(), "`minus` is not a key name");

        let keymap = keymap_ok(
            "[keys]\nsave = [\"ctrl+shift+w\", \"F2\"]\nquit = \"ctrl+q\"\nright = \"+\"\nleft = \"ctrl++\"\nrevert = []\n",
        );
        let save = PickerCommand::Save;
        assert_eq!(
            keymap.command(
                press(
                    KeyCode::Char('W'),
                    KeyModifiers::CONTROL | KeyModifiers::SHIFT
                ),
                Screen::Appearance
            ),
            Some(save)
        );
        assert_eq!(
            keymap.command(press(KeyCode::F(2), KeyModifiers::NONE), Screen::Appearance),
            Some(save)
        );
        assert_eq!(
            keymap.command(
                press(KeyCode::Char('s'), KeyModifiers::CONTROL),
                Screen::Appearance
            ),
            None
        );
        assert_eq!(
            keymap.command(
                press(KeyCode::Char('q'), KeyModifiers::NONE),
                Screen::Profiles
            ),
            None
        );
        assert_eq!(
            keymap.command(
                press(KeyCode::Char('q'), KeyModifiers::CONTROL),
                Screen::Profiles
            ),
            Some(PickerCommand::Quit)
        );
        assert_eq!(
            keymap.command(
                press(KeyCode::Char('+'), KeyModifiers::NONE),
                Screen::Appearance
            ),
            Some(PickerCommand::Right)
        );
        assert_eq!(
            keymap.command(
                press(KeyCode::Char('+'), KeyModifiers::CONTROL),
                Screen::Appearance
            ),
            Some(PickerCommand::Left)
        );
        assert_eq!(keymap.keys(PickerCommand::Revert), []);
        assert_eq!(keymap.keys(save)[0].to_string(), "Ctrl+Shift+W");
        assert_eq!(keymap.keys(PickerCommand::Left)[0].to_string(), "Ctrl++");
        assert_eq!(keymap.keys(PickerCommand::Quit)[0].to_string(), "Ctrl+Q");
    }

    fn keymap_ok(toml: &str) -> Keymap {
        keymap(toml).unwrap()
    }

    #[test]
    fn rejects_unknown_commands_values_and_keys() {
        for (toml, expected) in [
            (
                "[keys]\nsav = \"s\"",
                "`gui.settings.keys.sav` is not a picker command",
            ),
            ("[keys]\nsave = 1", "must be a key such as"),
            ("[keys]\nsave = [\"s\", 1]", "must list key strings"),
            (
                "[keys]\nsave = \"hyper+s\"",
                "names unknown key \"hyper+s\"",
            ),
            ("[keys]\nsave = \"\"", "names unknown key \"\""),
            ("[keys]\nsave = \"ctrl+\"", "names unknown key \"ctrl+\""),
            ("[keys]\nrefresh = \"f25\"", "names unknown key \"f25\""),
        ] {
            let error = keymap(toml).err().unwrap().to_string();
            assert!(error.contains(expected), "{toml}: {error}");
            assert!(error.ends_with("in `config.toml`"), "{error}");
        }
    }

    #[test]
    fn rejects_keys_shared_by_commands_on_one_screen_only() {
        let error = keymap("[keys]\nsave = \"q\"").err().unwrap().to_string();
        assert!(
            error.contains("binds q to both `quit` and `save`"),
            "{error}"
        );

        keymap_ok("[keys]\nclose-session = \"p\"");
    }

    #[test]
    fn errors_name_the_table_the_configuration_set_the_keys_in() {
        for (toml, expected) in [
            (
                "[keys]\nsave = 1",
                "`ghostty.settings.keys.save` must be a key such as",
            ),
            ("[keys]\nsave = \"q\"", "`ghostty.settings.keys` binds q"),
        ] {
            let error = keymap_at(&["ghostty", "settings", "keys"], toml)
                .err()
                .unwrap()
                .to_string();
            assert!(error.contains(expected), "{toml}: {error}");
        }
    }
}
