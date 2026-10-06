use mimux_models::{TerminalActionIcon, TerminalActionLabel, TerminalActionLabelError};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct CommandPaletteItemConfiguration {
    label: TerminalActionLabel,
    icon: TerminalActionIcon,
}

impl CommandPaletteItemConfiguration {
    pub(crate) fn try_new(
        label: String,
        icon_id: String,
    ) -> Result<Self, CommandPaletteItemConfigurationError> {
        Ok(Self {
            label: TerminalActionLabel::try_new(label).map_err(|error| match error {
                TerminalActionLabelError::TooLong => {
                    CommandPaletteItemConfigurationError::LabelTooLong
                }
                TerminalActionLabelError::Empty | TerminalActionLabelError::ControlCharacter => {
                    CommandPaletteItemConfigurationError::InvalidLabel
                }
            })?,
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
    LabelTooLong,
    InvalidIcon,
}
