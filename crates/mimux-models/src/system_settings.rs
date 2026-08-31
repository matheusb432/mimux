use thiserror::Error;

/// Selects the process-wide lifecycle used for terminal shells.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum TerminalShellLifecycle {
    Tmux,
    #[default]
    Shell,
}

impl TerminalShellLifecycle {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Tmux => "tmux",
            Self::Shell => "shell",
        }
    }
}

impl TryFrom<&str> for TerminalShellLifecycle {
    type Error = TerminalShellLifecycleError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        match value {
            "tmux" => Ok(Self::Tmux),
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
}

impl SystemSettings {
    #[must_use]
    pub const fn new(
        terminal_shell_lifecycle: TerminalShellLifecycle,
        autostart_enabled: bool,
    ) -> Self {
        Self {
            terminal_shell_lifecycle,
            autostart_enabled,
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
}

impl Default for SystemSettings {
    fn default() -> Self {
        Self::new(TerminalShellLifecycle::default(), false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lifecycle_storage_values_are_exact_and_default_to_direct_shell() {
        assert_eq!(
            TerminalShellLifecycle::default(),
            TerminalShellLifecycle::Shell
        );
        assert_eq!(TerminalShellLifecycle::Tmux.as_str(), "tmux");
        assert_eq!(TerminalShellLifecycle::Shell.as_str(), "shell");
        assert_eq!(
            TerminalShellLifecycle::try_from("shell").unwrap(),
            TerminalShellLifecycle::Shell
        );
        assert!(TerminalShellLifecycle::try_from("direct").is_err());
    }

    #[test]
    fn system_settings_default_to_direct_shell_with_autostart_disabled() {
        assert_eq!(
            SystemSettings::default(),
            SystemSettings::new(TerminalShellLifecycle::Shell, false)
        );
    }
}
