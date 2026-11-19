//! Clawd's saved state under `$XDG_STATE_HOME/mimux-pet`, which the pet keeps and other native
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
/// Where the `clawd-stage` binary kept the same files.
const LEGACY_STATE_DIRECTORY_NAME: &str = "clawd-stage";

pub const SCALE_FILE_NAME: &str = "desk-scale.json";
pub const MONITOR_FILE_NAME: &str = "desk-monitor.json";
pub const POSITION_FILE_NAME: &str = "desk-position";
pub const BOUNDS_FILE_NAME: &str = "desk-bounds.json";
pub const USAGE_WIDGET_FILE_NAME: &str = mimux_wire::usage_display::USAGE_WIDGET_FILE_NAME;
/// Every file the legacy binary saved, which the first writer copies.
const LEGACY_FILE_NAMES: [&str; 5] = [
    SCALE_FILE_NAME,
    MONITOR_FILE_NAME,
    POSITION_FILE_NAME,
    BOUNDS_FILE_NAME,
    USAGE_WIDGET_FILE_NAME,
];
pub const FILE_BYTES_MAX: u64 = mimux_wire::usage_display::PET_STATE_FILE_BYTES_MAX;

/// The pet's state directory and the legacy one it replaced, inside one state home.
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

    /// The named file where a reader finds it: in the legacy directory only while the current
    /// one does not exist yet, since the pet's first start copies it from there.
    pub fn readable_file_path(&self, name: &str) -> io::Result<PathBuf> {
        let directory = self.path();
        Ok(if directory.try_exists()? {
            directory.join(name)
        } else {
            self.state_home.join(LEGACY_STATE_DIRECTORY_NAME).join(name)
        })
    }

    /// Copies what the legacy binary saved into a state directory that does not exist yet, so the
    /// first writer keeps Clawd's size, place, and settings. The legacy directory stays for a
    /// rollback.
    pub fn copy_legacy_state(&self) -> io::Result<()> {
        let directory = self.path();
        let legacy_directory = self.state_home.join(LEGACY_STATE_DIRECTORY_NAME);
        if directory.try_exists()? || !legacy_directory.is_dir() {
            return Ok(());
        }
        // One rename makes the copy whole. Each process stages its own copy, so a pet and a
        // settings surface migrating at once never fill each other's.
        let staging_directory = self
            .state_home
            .join(format!("{STATE_DIRECTORY_NAME}.{}.tmp", std::process::id()));
        remove_directory_if_present(&staging_directory)?;
        fs::create_dir(&staging_directory)?;
        // A legacy file that cannot be read counts as never saved, as it would for the pet.
        let copied = LEGACY_FILE_NAMES
            .into_iter()
            .try_for_each(|name| match read(&legacy_directory.join(name)) {
                Ok(Some(text)) => write_atomically(&staging_directory.join(name), text.as_bytes()),
                Ok(None) | Err(_) => Ok(()),
            })
            .and_then(|()| fs::rename(&staging_directory, &directory));
        if copied.is_err() {
            let _ = fs::remove_dir_all(&staging_directory);
            if directory.try_exists()? {
                return Ok(());
            }
        }
        copied
    }
}

fn remove_directory_if_present(path: &Path) -> io::Result<()> {
    match fs::remove_dir_all(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

/// The file's text, or `None` when it is missing. A file larger than any Clawd writes fails with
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
/// is created fresh, so a link planted under its name is never followed. It is not synced: Clawd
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

    #[test]
    fn a_first_writer_copies_the_legacy_files_and_leaves_them_in_place() -> io::Result<()> {
        let state_home = tempfile::tempdir()?;
        let state = PetStateDirectory::in_state_home(state_home.path().to_owned());
        let legacy_directory = state_home.path().join(LEGACY_STATE_DIRECTORY_NAME);
        fs::create_dir(&legacy_directory)?;
        fs::write(legacy_directory.join(POSITION_FILE_NAME), "0 776\n")?;
        fs::write(legacy_directory.join(SCALE_FILE_NAME), "200")?;
        fs::write(legacy_directory.join("desk.log"), "not saved state")?;
        assert_eq!(
            state.readable_file_path(SCALE_FILE_NAME)?,
            legacy_directory.join(SCALE_FILE_NAME)
        );

        state.copy_legacy_state()?;

        let mut copied = fs::read_dir(state.path())?
            .map(|entry| Ok(entry?.file_name()))
            .collect::<io::Result<Vec<_>>>()?;
        copied.sort();
        assert_eq!(copied, [POSITION_FILE_NAME, SCALE_FILE_NAME]);
        assert_eq!(
            read(&state.file_path(POSITION_FILE_NAME))?.as_deref(),
            Some("0 776\n")
        );
        assert_eq!(
            read(&legacy_directory.join(SCALE_FILE_NAME))?.as_deref(),
            Some("200")
        );
        assert_eq!(
            state.readable_file_path(SCALE_FILE_NAME)?,
            state.file_path(SCALE_FILE_NAME)
        );
        let mut entries = fs::read_dir(state_home.path())?
            .map(|entry| Ok(entry?.file_name()))
            .collect::<io::Result<Vec<_>>>()?;
        entries.sort();
        assert_eq!(entries, [LEGACY_STATE_DIRECTORY_NAME, STATE_DIRECTORY_NAME]);
        Ok(())
    }

    #[test]
    fn an_existing_state_directory_keeps_its_own_files() -> io::Result<()> {
        let state_home = tempfile::tempdir()?;
        let state = PetStateDirectory::in_state_home(state_home.path().to_owned());
        let legacy_directory = state_home.path().join(LEGACY_STATE_DIRECTORY_NAME);
        fs::create_dir(&legacy_directory)?;
        fs::write(legacy_directory.join(SCALE_FILE_NAME), "200")?;
        fs::create_dir(state.path())?;

        state.copy_legacy_state()?;

        assert_eq!(read(&state.file_path(SCALE_FILE_NAME))?, None);
        Ok(())
    }
}
