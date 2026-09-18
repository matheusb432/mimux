use mimux_models::{TerminalActionIcon, TerminalActionLabel};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct CommandPaletteItemConfiguration {
    label: TerminalActionLabel,
    icon: TerminalActionIcon,
}

impl CommandPaletteItemConfiguration {
    pub(crate) fn try_new(
        label: &str,
        icon_id: &str,
    ) -> Result<Self, CommandPaletteItemConfigurationError> {
        Ok(Self {
            label: TerminalActionLabel::try_new(label)
                .map_err(|_| CommandPaletteItemConfigurationError::InvalidLabel)?,
            icon: TerminalActionIcon::try_new(icon_id)
                .map_err(|_| CommandPaletteItemConfigurationError::InvalidIcon)?,
        })
    }

    pub(crate) fn into_parts(self) -> (TerminalActionLabel, TerminalActionIcon) {
        (self.label, self.icon)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CommandPaletteItemConfigurationError {
    InvalidLabel,
    InvalidIcon,
}
