//! The phone's computer list file: the file in the app's external storage that names the computers
//! the app wakes, which adb can write without root.

use std::{
    fs, io,
    path::{Path, PathBuf},
    time::SystemTime,
};

use mimux_models::phone_computer_list::PhoneComputerList;
use mimux_wire::phone_computer_list::{PhoneComputerListTomlError, phone_computer_list_from_toml};

/// The computer list's file, in the app's external files directory, where adb can write it.
#[derive(Clone, Debug)]
pub struct ComputerListFile {
    path: PathBuf,
}

/// What tells one version of the list file from another without reading it: its modification time
/// and length, or nothing while there is no file.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct ComputerListVersion(Option<(Option<SystemTime>, u64)>);

impl ComputerListFile {
    pub const FILE_NAME: &str = "computers.toml";

    #[must_use]
    pub fn in_directory(directory: &Path) -> Self {
        Self {
            path: directory.join(Self::FILE_NAME),
        }
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The list, or `None` when the phone has no list file.
    pub fn load(&self) -> Result<Option<PhoneComputerList>, LoadComputerListError> {
        match fs::read_to_string(&self.path) {
            Ok(text) => Ok(Some(phone_computer_list_from_toml(&text)?)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(LoadComputerListError::Read(error)),
        }
    }

    /// The file's version now; a file whose metadata cannot be read counts as absent.
    pub(crate) fn version(&self) -> ComputerListVersion {
        ComputerListVersion(
            fs::metadata(&self.path)
                .ok()
                .map(|metadata| (metadata.modified().ok(), metadata.len())),
        )
    }
}

#[derive(Debug, thiserror::Error)]
pub enum LoadComputerListError {
    #[error("cannot read the computer list: {0}")]
    Read(#[source] io::Error),
    #[error(transparent)]
    Invalid(#[from] PhoneComputerListTomlError),
}
