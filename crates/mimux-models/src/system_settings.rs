use thiserror::Error;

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

/// Names a supported terminal multiplexer that owns persistent sessions.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum TerminalMultiplexer {
    Tmux,
    Zellij,
}

impl TerminalMultiplexer {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Tmux => "tmux",
            Self::Zellij => "zellij",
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
        Self::Multiplexer(TerminalMultiplexer::Zellij),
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
            "zellij" => Ok(Self::Multiplexer(TerminalMultiplexer::Zellij)),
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

/// Global settings shared by every profile and client device.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SystemSettings {
    terminal_shell_lifecycle: TerminalShellLifecycle,
    autostart_enabled: bool,
    file_icon_theme: FileIconTheme,
}

impl SystemSettings {
    #[must_use]
    pub const fn new(
        terminal_shell_lifecycle: TerminalShellLifecycle,
        autostart_enabled: bool,
        file_icon_theme: FileIconTheme,
    ) -> Self {
        Self {
            terminal_shell_lifecycle,
            autostart_enabled,
            file_icon_theme,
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
}

impl Default for SystemSettings {
    fn default() -> Self {
        Self::new(
            TerminalShellLifecycle::default(),
            false,
            FileIconTheme::default(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_icon_theme_storage_values_are_closed_and_default_to_catppuccin_latte() {
        assert_eq!(FileIconTheme::default(), FileIconTheme::CatppuccinLatte);
        for theme in FileIconTheme::ALL {
            assert_eq!(FileIconTheme::try_from(theme.as_str()).unwrap(), theme);
        }
        assert!(FileIconTheme::try_from("catppuccin_mocha").is_err());
    }

    #[test]
    fn lifecycle_storage_values_are_exact_and_default_to_direct_shell() {
        assert_eq!(
            TerminalShellLifecycle::default(),
            TerminalShellLifecycle::Shell
        );
        assert_eq!(
            TerminalShellLifecycle::ALL.map(TerminalShellLifecycle::as_str),
            ["shell", "tmux", "zellij"]
        );
        for lifecycle in TerminalShellLifecycle::ALL {
            assert_eq!(
                TerminalShellLifecycle::try_from(lifecycle.as_str()).unwrap(),
                lifecycle
            );
        }
        assert!(TerminalShellLifecycle::try_from("direct").is_err());
        assert!(TerminalShellLifecycle::try_from("Zellij").is_err());
    }

    #[test]
    fn system_settings_default_to_direct_shell_with_autostart_disabled() {
        assert_eq!(
            SystemSettings::default(),
            SystemSettings::new(
                TerminalShellLifecycle::Shell,
                false,
                FileIconTheme::CatppuccinLatte,
            )
        );
    }
}
