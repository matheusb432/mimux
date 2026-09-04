use mimux_models::{CmdPaletteIcon, CmdPaletteItemLabel};

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct CommandPaletteItemConfiguration {
    label: CmdPaletteItemLabel,
    icon: CmdPaletteIcon,
}

impl CommandPaletteItemConfiguration {
    pub(crate) fn try_new(
        label: &str,
        icon_id: &str,
    ) -> Result<Self, CommandPaletteItemConfigurationError> {
        Ok(Self {
            label: CmdPaletteItemLabel::try_new(label)
                .map_err(|_| CommandPaletteItemConfigurationError::InvalidLabel)?,
            icon: CmdPaletteIcon::try_new(icon_id)
                .map_err(|_| CommandPaletteItemConfigurationError::InvalidIcon)?,
        })
    }

    pub(crate) fn into_parts(self) -> (CmdPaletteItemLabel, CmdPaletteIcon) {
        (self.label, self.icon)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum CommandPaletteItemConfigurationError {
    InvalidLabel,
    InvalidIcon,
}
