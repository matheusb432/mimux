//! What the Settings tab runs: the CLI's settings picker on the Appearance section, for the
//! window's port and Mimux configuration.
//!
//! `cargo install` puts `mimux` beside `mimux-gui`, so the executable's directory is searched
//! before `PATH`. The search runs each time the tab opens, so installing `mimux` while the window
//! runs takes effect at the next open.

use std::{
    ffi::{OsStr, OsString},
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
};

use mimux_models::connections::ConfiguredServerPort;

use crate::tab_terminal::ProgramCommand;

const PROGRAM_NAME: &str = "mimux";
/// Points the picker at the window's configuration, as the CLI reads it.
const CONFIGURATION_VARIABLE: &str = "MIMUX_CONFIG";

/// Where `mimux` is looked for, in order.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ProgramSearch {
    directories: Vec<PathBuf>,
}

impl ProgramSearch {
    /// The directory of `executable`, the running `mimux-gui`, then `path`'s directories. Relative
    /// directories, including the empty one that names the working directory, are skipped.
    #[must_use]
    pub fn new(executable: Option<&Path>, path: Option<&OsStr>) -> Self {
        let directories = executable
            .and_then(Path::parent)
            .map(Path::to_path_buf)
            .into_iter()
            .chain(path.into_iter().flat_map(std::env::split_paths))
            .filter(|directory| directory.is_absolute())
            .collect();
        Self { directories }
    }

    /// The running executable's directory, then the process's `PATH`.
    #[must_use]
    pub fn from_process() -> Self {
        Self::new(
            std::env::current_exe().ok().as_deref(),
            std::env::var_os("PATH").as_deref(),
        )
    }

    /// The first executable file named `name`.
    fn find(&self, name: &str) -> Option<PathBuf> {
        self.directories
            .iter()
            .map(|directory| directory.join(name))
            .find(|candidate| is_executable(candidate))
    }
}

fn is_executable(path: &Path) -> bool {
    std::fs::metadata(path)
        .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
}

#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum SettingsProgramError {
    #[error("no `mimux` executable is beside mimux-gui or on PATH")]
    NotFound,
}

/// The settings picker for one window.
#[derive(Clone, Debug)]
pub struct SettingsProgram {
    port: ConfiguredServerPort,
    configuration: PathBuf,
    search: ProgramSearch,
}

impl SettingsProgram {
    /// `configuration` is the Mimux configuration file the window reads.
    #[must_use]
    pub const fn new(
        port: ConfiguredServerPort,
        configuration: PathBuf,
        search: ProgramSearch,
    ) -> Self {
        Self {
            port,
            configuration,
            search,
        }
    }

    /// `mimux --port <port> ghostty settings --section appearance`, reading the window's
    /// configuration.
    pub fn command(&self) -> Result<ProgramCommand, SettingsProgramError> {
        let program = self
            .search
            .find(PROGRAM_NAME)
            .ok_or(SettingsProgramError::NotFound)?;
        let port = self.port.to_string();
        let arguments = [
            "--port",
            port.as_str(),
            "ghostty",
            "settings",
            "--section",
            "appearance",
        ]
        .map(OsString::from)
        .to_vec();
        Ok(ProgramCommand::new(program.into(), arguments)
            .with_variable(CONFIGURATION_VARIABLE, &self.configuration))
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn write_program(path: &Path, mode: u32) {
        fs::write(path, "#!/bin/sh\n").unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    #[test]
    fn the_search_starts_beside_the_executable_and_skips_relative_path_entries() {
        let search = ProgramSearch::new(
            Some(Path::new("/opt/tools/bin/mimux-gui")),
            Some(OsStr::new("/usr/local/bin::relative/bin:/usr/bin")),
        );
        assert_eq!(
            search.directories,
            ["/opt/tools/bin", "/usr/local/bin", "/usr/bin"].map(PathBuf::from)
        );
        assert_eq!(
            ProgramSearch::new(None, None).directories,
            Vec::<PathBuf>::new()
        );
    }

    #[test]
    fn the_first_executable_mimux_wins() {
        let root = tempfile::tempdir().unwrap();
        let [beside, unexecutable, on_path] =
            ["beside", "unexecutable", "on-path"].map(|name| root.path().join(name));
        for directory in [&beside, &unexecutable, &on_path] {
            fs::create_dir(directory).unwrap();
        }
        write_program(&unexecutable.join(PROGRAM_NAME), 0o644);
        write_program(&on_path.join(PROGRAM_NAME), 0o755);
        let search = ProgramSearch {
            directories: vec![beside.clone(), unexecutable, on_path.clone()],
        };
        assert_eq!(search.find(PROGRAM_NAME), Some(on_path.join(PROGRAM_NAME)));
        write_program(&beside.join(PROGRAM_NAME), 0o755);
        assert_eq!(search.find(PROGRAM_NAME), Some(beside.join(PROGRAM_NAME)));
        assert_eq!(search.find("mimux-missing"), None);
    }

    #[test]
    fn a_missing_mimux_is_reported() {
        let program = SettingsProgram::new(
            ConfiguredServerPort::try_new(7681).unwrap(),
            PathBuf::from("/invented/config.toml"),
            ProgramSearch::default(),
        );
        assert_eq!(
            program.command().unwrap_err(),
            SettingsProgramError::NotFound
        );
    }
}
