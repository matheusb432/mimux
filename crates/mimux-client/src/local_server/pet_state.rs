//! Mimo's saved state under `$XDG_STATE_HOME/mimux-pet`, which the pet keeps and other native
//! surfaces read and patch. Each file is replaced whole: a reader never sees half of one, and a
//! crash mid-write leaves the previous file in place.

use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read as _, Write as _},
    mem::DropGuard,
    os::unix::fs::OpenOptionsExt as _,
    path::{Path, PathBuf},
};

const STATE_DIRECTORY_NAME: &str = mimux_wire::usage_display::PET_STATE_DIRECTORY_NAME;

pub const SCALE_FILE_NAME: &str = "desk-scale.json";
pub const LOOK_FILE_NAME: &str = "desk-look.json";
pub const MONITOR_FILE_NAME: &str = "desk-monitor.json";
pub const POSITION_FILE_NAME: &str = "desk-position";
pub const BOUNDS_FILE_NAME: &str = "desk-bounds.json";
pub const USAGE_WIDGET_FILE_NAME: &str = mimux_wire::usage_display::USAGE_WIDGET_FILE_NAME;
pub const FILE_BYTES_MAX: u64 = mimux_wire::usage_display::PET_STATE_FILE_BYTES_MAX;

/// The pet's state directory inside one state home.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PetStateDirectory {
    state_home: PathBuf,
}

impl PetStateDirectory {
    /// `$XDG_STATE_HOME`, or `~/.local/state` when it is unset or empty.
    #[must_use]
    pub fn from_environment() -> Option<Self> {
        std::env::var_os("XDG_STATE_HOME")
            .filter(|path| !path.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state"))
            })
            .map(Self::in_state_home)
    }

    #[must_use]
    pub const fn in_state_home(state_home: PathBuf) -> Self {
        Self { state_home }
    }

    #[must_use]
    pub fn path(&self) -> PathBuf {
        self.state_home.join(STATE_DIRECTORY_NAME)
    }

    #[must_use]
    pub fn file_path(&self, name: &str) -> PathBuf {
        self.path().join(name)
    }
}

/// The file's text, or `None` when it is missing. A file larger than any Mimo writes fails with
/// [`io::ErrorKind::FileTooLarge`].
pub fn read(path: &Path) -> io::Result<Option<String>> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    let mut text = String::new();
    file.take(FILE_BYTES_MAX + 1).read_to_string(&mut text)?;
    if text.len() as u64 > FILE_BYTES_MAX {
        return Err(io::Error::new(
            io::ErrorKind::FileTooLarge,
            format!("larger than {FILE_BYTES_MAX} bytes"),
        ));
    }
    Ok(Some(text))
}

/// Writes `bytes` to a staging file beside `path`, then renames it over `path`. The staging file
/// is created fresh, so a link planted under its name is never followed. It is not synced: Mimo
/// saves on his frame loop, where a sync can stall him for seconds under disk load, and a killed
/// process still leaves either the old file or the new one.
pub fn write_atomically(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let staging_path = staging_path(path)?;
    match fs::remove_file(&staging_path) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    let partial_staging_file = DropGuard::new(&staging_path, |staging_path| {
        let _ = fs::remove_file(staging_path);
    });
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&staging_path)?
        .write_all(bytes)?;
    fs::rename(&staging_path, path)?;
    DropGuard::dismiss(partial_staging_file);
    Ok(())
}

/// `<name>.<process>.tmp` beside the file, which readers that pick files by extension skip and
/// another process writing the same file never shares.
fn staging_path(path: &Path) -> io::Result<PathBuf> {
    let mut file_name = path
        .file_name()
        .ok_or_else(|| io::Error::other(format!("{} names no file", path.display())))?
        .to_os_string();
    file_name.push(format!(".{}.tmp", std::process::id()));
    Ok(path.with_file_name(file_name))
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::{PermissionsExt as _, symlink};

    use super::*;

    #[test]
    fn replaces_the_file_whole_and_leaves_no_staging_file() -> io::Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("usage.json");
        fs::write(&path, b"old")?;

        write_atomically(&path, b"new")?;

        assert_eq!(fs::read(&path)?, b"new");
        assert_eq!(fs::metadata(&path)?.permissions().mode() & 0o777, 0o600);
        assert_eq!(fs::read_dir(directory.path())?.count(), 1);
        Ok(())
    }

    #[test]
    fn a_link_planted_as_the_staging_file_is_replaced_not_followed() -> io::Result<()> {
        let directory = tempfile::tempdir()?;
        let target = directory.path().join("elsewhere");
        fs::write(&target, b"untouched")?;
        let path = directory.path().join("desk-bounds.json");
        symlink(&target, staging_path(&path)?)?;

        write_atomically(&path, b"{}")?;

        assert_eq!(fs::read(&target)?, b"untouched");
        assert_eq!(fs::read(&path)?, b"{}");
        Ok(())
    }

    #[test]
    fn a_missing_file_reads_as_never_saved_and_an_oversized_one_fails() -> io::Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("desk-bounds.json");
        assert_eq!(read(&path)?, None);

        fs::write(&path, vec![b' '; 4097])?;
        assert!(read(&path).is_err());

        write_atomically(&path, b"{}")?;
        assert_eq!(read(&path)?.as_deref(), Some("{}"));
        Ok(())
    }
}
