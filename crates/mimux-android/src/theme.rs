//! The theme setting and the file on the phone that keeps it across restarts.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use crate::screens::ThemeSetting;

impl ThemeSetting {
    pub const ALL: [Self; 6] = [
        Self::FollowPhone,
        Self::Mimux,
        Self::Clay,
        Self::Paper,
        Self::Nocturne,
        Self::Fjord,
    ];

    /// The setting's name in its file, which stays the same as the app changes.
    #[must_use]
    pub const fn stored_name(self) -> &'static str {
        match self {
            Self::FollowPhone => "follow-phone",
            Self::Mimux => "mimux",
            Self::Clay => "clay",
            Self::Paper => "paper",
            Self::Nocturne => "nocturne",
            Self::Fjord => "fjord",
        }
    }

    /// The setting a file holds, or `None` for text that names none.
    #[must_use]
    pub fn from_stored_name(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|setting| setting.stored_name() == name.trim())
    }
}

/// The file that keeps the theme setting, in the app's own data directory.
#[derive(Clone, Debug)]
pub struct ThemeSettingFile {
    path: PathBuf,
}

impl ThemeSettingFile {
    const FILE_NAME: &str = "theme";

    #[must_use]
    pub fn in_directory(directory: &Path) -> Self {
        Self {
            path: directory.join(Self::FILE_NAME),
        }
    }

    /// The kept setting, or following the phone when none was chosen yet. A file that names no
    /// setting is an error, which leaves the caller to fall back to the default.
    pub fn load(&self) -> Result<ThemeSetting, LoadThemeSettingError> {
        match fs::read_to_string(&self.path) {
            Ok(text) => {
                ThemeSetting::from_stored_name(&text).ok_or(LoadThemeSettingError::Unknown(text))
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(ThemeSetting::FollowPhone),
            Err(error) => Err(LoadThemeSettingError::Read(error)),
        }
    }

    /// Keeps the setting, replacing the file whole so a stopped write leaves the earlier one.
    pub fn save(&self, setting: ThemeSetting) -> io::Result<()> {
        let staging = self.path.with_extension("new");
        fs::write(&staging, setting.stored_name())?;
        fs::rename(&staging, &self.path)
    }
}

#[derive(Debug, thiserror::Error)]
pub enum LoadThemeSettingError {
    #[error("cannot read the theme setting: {0}")]
    Read(#[source] io::Error),
    #[error("the theme setting file names no setting: {0:?}")]
    Unknown(String),
}

#[cfg(test)]
mod tests {
    use super::ThemeSetting;

    #[test]
    fn every_setting_reads_back_from_its_stored_name() {
        for setting in ThemeSetting::ALL {
            assert_eq!(
                ThemeSetting::from_stored_name(setting.stored_name()),
                Some(setting)
            );
        }
        assert_eq!(
            ThemeSetting::from_stored_name("fjord\n"),
            Some(ThemeSetting::Fjord)
        );
        for unknown in ["", "dark", "Mimux", "follow_phone"] {
            assert_eq!(ThemeSetting::from_stored_name(unknown), None, "{unknown:?}");
        }
    }
}
