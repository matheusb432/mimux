use thiserror::Error;

use crate::terminal_activity::TerminalTitle;

/// Selects the file and folder icon catalog rendered by browser clients.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum FileIconTheme {
    #[default]
    CatppuccinLatte,
    CatppuccinMacchiato,
    Material,
}

impl FileIconTheme {
    pub const ALL: [Self; 3] = [
        Self::CatppuccinLatte,
        Self::CatppuccinMacchiato,
        Self::Material,
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CatppuccinLatte => "catppuccin_latte",
            Self::CatppuccinMacchiato => "catppuccin_macchiato",
            Self::Material => "material",
        }
    }
}

impl TryFrom<&str> for FileIconTheme {
    type Error = FileIconThemeError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        match value {
            "catppuccin_latte" => Ok(Self::CatppuccinLatte),
            "catppuccin_macchiato" => Ok(Self::CatppuccinMacchiato),
            "material" => Ok(Self::Material),
            value => Err(FileIconThemeError {
                value: value.to_owned(),
            }),
        }
    }
}

#[derive(Clone, Debug, Error, Eq, PartialEq)]
#[error("unsupported file icon theme: {value}")]
pub struct FileIconThemeError {
    value: String,
}

/// Selects what each terminal tab shows: its name, the title its program set, or both.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum TerminalTabTitleMode {
    #[default]
    Name,
    Terminal,
    NameAndTerminal,
}

impl TerminalTabTitleMode {
    pub const ALL: [Self; 3] = [Self::Name, Self::Terminal, Self::NameAndTerminal];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Name => "name",
            Self::Terminal => "terminal",
            Self::NameAndTerminal => "name_and_terminal",
        }
    }

    /// A tab whose program set no title shows its name.
    #[must_use]
    pub fn label(self, name: &str, title: Option<&TerminalTitle>) -> String {
        match (self, title) {
            (Self::Terminal, Some(title)) => title.to_string(),
            (Self::NameAndTerminal, Some(title)) => format!("{name} | {title}"),
            (Self::Name, _) | (_, None) => name.to_owned(),
        }
    }
}

impl TryFrom<&str> for TerminalTabTitleMode {
    type Error = TerminalTabTitleModeError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        match value {
            "name" => Ok(Self::Name),
            "terminal" => Ok(Self::Terminal),
            "name_and_terminal" => Ok(Self::NameAndTerminal),
            value => Err(TerminalTabTitleModeError {
                value: value.to_owned(),
            }),
        }
    }
}

#[derive(Clone, Debug, Error, Eq, PartialEq)]
#[error("unsupported terminal tab title mode: {value}")]
pub struct TerminalTabTitleModeError {
    value: String,
}

/// Names a supported terminal multiplexer that owns persistent sessions.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum TerminalMultiplexer {
    Tmux,
    /// herdr-core, which keeps one terminal per session.
    HerdrCore,
}

impl TerminalMultiplexer {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Tmux => "tmux",
            Self::HerdrCore => "herdr-core",
        }
    }
}

/// Selects the process-wide lifecycle used for terminal shells.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum TerminalShellLifecycle {
    /// Attaches persistent sessions owned by an external multiplexer.
    Multiplexer(TerminalMultiplexer),
    /// Runs login shells owned by the Mimux server process.
    #[default]
    Shell,
}

impl TerminalShellLifecycle {
    pub const ALL: [Self; 3] = [
        Self::Shell,
        Self::Multiplexer(TerminalMultiplexer::Tmux),
        Self::Multiplexer(TerminalMultiplexer::HerdrCore),
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Multiplexer(multiplexer) => multiplexer.as_str(),
            Self::Shell => "shell",
        }
    }

    /// Returns the multiplexer that owns persistent sessions, or `None` for direct shells.
    #[must_use]
    pub const fn multiplexer(self) -> Option<TerminalMultiplexer> {
        match self {
            Self::Multiplexer(multiplexer) => Some(multiplexer),
            Self::Shell => None,
        }
    }
}

impl TryFrom<&str> for TerminalShellLifecycle {
    type Error = TerminalShellLifecycleError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        match value {
            "tmux" => Ok(Self::Multiplexer(TerminalMultiplexer::Tmux)),
            "herdr-core" => Ok(Self::Multiplexer(TerminalMultiplexer::HerdrCore)),
            "shell" => Ok(Self::Shell),
            value => Err(TerminalShellLifecycleError {
                value: value.to_owned(),
            }),
        }
    }
}

#[derive(Clone, Debug, Error, Eq, PartialEq)]
#[error("unsupported terminal shell lifecycle: {value}")]
pub struct TerminalShellLifecycleError {
    value: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PowerSource {
    PluggedIn,
    Battery,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KeepAwake {
    AgentsAndTerminals,
    Terminals,
    Off,
}

impl KeepAwake {
    pub const ALL: [Self; 3] = [Self::AgentsAndTerminals, Self::Terminals, Self::Off];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AgentsAndTerminals => "agents_and_terminals",
            Self::Terminals => "terminals",
            Self::Off => "off",
        }
    }

    #[must_use]
    pub const fn holds_for_agents(self) -> bool {
        matches!(self, Self::AgentsAndTerminals)
    }

    #[must_use]
    pub const fn holds_for_terminals(self) -> bool {
        matches!(self, Self::AgentsAndTerminals | Self::Terminals)
    }
}

impl TryFrom<&str> for KeepAwake {
    type Error = KeepAwakeError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        Self::ALL
            .into_iter()
            .find(|mode| mode.as_str() == value)
            .ok_or_else(|| KeepAwakeError {
                value: value.to_owned(),
            })
    }
}

#[derive(Clone, Debug, Error, Eq, PartialEq)]
#[error("unsupported keep-awake mode: {value} (expected agents_and_terminals, terminals or off)")]
pub struct KeepAwakeError {
    value: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct KeepAwakeSettings {
    pub plugged_in: KeepAwake,
    pub on_battery: KeepAwake,
}

impl KeepAwakeSettings {
    #[must_use]
    pub const fn mode(self, source: PowerSource) -> KeepAwake {
        match source {
            PowerSource::PluggedIn => self.plugged_in,
            PowerSource::Battery => self.on_battery,
        }
    }
}

impl Default for KeepAwakeSettings {
    fn default() -> Self {
        Self {
            plugged_in: KeepAwake::AgentsAndTerminals,
            on_battery: KeepAwake::Terminals,
        }
    }
}

/// Global settings shared by every profile and client device.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SystemSettings {
    terminal_shell_lifecycle: TerminalShellLifecycle,
    autostart_enabled: bool,
    file_icon_theme: FileIconTheme,
    terminal_tab_title_mode: TerminalTabTitleMode,
    keep_awake: KeepAwakeSettings,
}

impl SystemSettings {
    #[must_use]
    pub const fn new(
        terminal_shell_lifecycle: TerminalShellLifecycle,
        autostart_enabled: bool,
        file_icon_theme: FileIconTheme,
        terminal_tab_title_mode: TerminalTabTitleMode,
        keep_awake: KeepAwakeSettings,
    ) -> Self {
        Self {
            terminal_shell_lifecycle,
            autostart_enabled,
            file_icon_theme,
            terminal_tab_title_mode,
            keep_awake,
        }
    }

    #[must_use]
    pub const fn terminal_shell_lifecycle(self) -> TerminalShellLifecycle {
        self.terminal_shell_lifecycle
    }

    #[must_use]
    pub const fn autostart_enabled(self) -> bool {
        self.autostart_enabled
    }

    #[must_use]
    pub const fn file_icon_theme(self) -> FileIconTheme {
        self.file_icon_theme
    }

    #[must_use]
    pub const fn keep_awake(self) -> KeepAwakeSettings {
        self.keep_awake
    }

    #[must_use]
    pub const fn terminal_tab_title_mode(self) -> TerminalTabTitleMode {
        self.terminal_tab_title_mode
    }
}

impl Default for SystemSettings {
    fn default() -> Self {
        Self::new(
            TerminalShellLifecycle::default(),
            false,
            FileIconTheme::default(),
            TerminalTabTitleMode::default(),
            KeepAwakeSettings::default(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sleep_holds_follow_the_power_source_and_the_selected_activity() {
        let settings = SystemSettings::default().keep_awake();
        assert_eq!(
            settings.mode(PowerSource::PluggedIn),
            KeepAwake::AgentsAndTerminals
        );
        assert_eq!(settings.mode(PowerSource::Battery), KeepAwake::Terminals);
        let custom = KeepAwakeSettings {
            plugged_in: KeepAwake::Off,
            on_battery: KeepAwake::AgentsAndTerminals,
        };
        assert_eq!(custom.mode(PowerSource::PluggedIn), KeepAwake::Off);
        assert_eq!(
            custom.mode(PowerSource::Battery),
            KeepAwake::AgentsAndTerminals
        );

        for (mode, agents, terminals) in [
            (KeepAwake::AgentsAndTerminals, true, true),
            (KeepAwake::Terminals, false, true),
            (KeepAwake::Off, false, false),
        ] {
            assert_eq!(mode.holds_for_agents(), agents);
            assert_eq!(mode.holds_for_terminals(), terminals);
            assert_eq!(KeepAwake::try_from(mode.as_str()), Ok(mode));
        }
        assert!(KeepAwake::try_from("agents").is_err());
    }

    #[test]
    fn file_icon_theme_storage_values_are_closed_and_default_to_catppuccin_latte() {
        assert_eq!(FileIconTheme::default(), FileIconTheme::CatppuccinLatte);
        for theme in FileIconTheme::ALL {
            assert_eq!(FileIconTheme::try_from(theme.as_str()).unwrap(), theme);
        }
        assert!(FileIconTheme::try_from("catppuccin_mocha").is_err());
    }

    #[test]
    fn tab_title_modes_round_trip_their_storage_values() {
        for mode in TerminalTabTitleMode::ALL {
            assert_eq!(TerminalTabTitleMode::try_from(mode.as_str()).unwrap(), mode);
        }
        assert!(TerminalTabTitleMode::try_from("title").is_err());
    }

    #[test]
    fn tab_labels_fall_back_to_the_name_without_a_title() {
        let title = TerminalTitle::from_text("\u{2733} Fix bug");
        let label = |mode: TerminalTabTitleMode, title| mode.label("work", title);
        assert_eq!(label(TerminalTabTitleMode::Name, title.as_ref()), "work");
        assert_eq!(
            label(TerminalTabTitleMode::Terminal, title.as_ref()),
            "\u{2733} Fix bug"
        );
        assert_eq!(
            label(TerminalTabTitleMode::NameAndTerminal, title.as_ref()),
            "work | \u{2733} Fix bug"
        );
        for mode in TerminalTabTitleMode::ALL {
            assert_eq!(label(mode, None), "work");
        }
    }

    #[test]
    fn lifecycle_storage_values_are_exact_and_default_to_direct_shell() {
        assert_eq!(
            TerminalShellLifecycle::default(),
            TerminalShellLifecycle::Shell
        );
        assert_eq!(
            TerminalShellLifecycle::ALL.map(TerminalShellLifecycle::as_str),
            ["shell", "tmux", "herdr-core"]
        );
        for lifecycle in TerminalShellLifecycle::ALL {
            assert_eq!(
                TerminalShellLifecycle::try_from(lifecycle.as_str()).unwrap(),
                lifecycle
            );
        }
        assert!(TerminalShellLifecycle::try_from("direct").is_err());
        assert!(TerminalShellLifecycle::try_from("zellij").is_err());
        assert!(TerminalShellLifecycle::try_from("herdr").is_err());
    }

    #[test]
    fn system_settings_default_to_direct_shell_with_autostart_disabled() {
        assert_eq!(
            SystemSettings::default(),
            SystemSettings::new(
                TerminalShellLifecycle::Shell,
                false,
                FileIconTheme::CatppuccinLatte,
                TerminalTabTitleMode::Name,
                KeepAwakeSettings::default(),
            )
        );
    }
}
