//! Files the pet and its panels share or keep across restarts, each replaced whole: a reader never
//! sees half of one, and a crash mid-write leaves the previous file in place.

use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};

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
    let written = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&staging_path)
        .and_then(|mut file| file.write_all(bytes))
        .and_then(|()| fs::rename(&staging_path, path));
    if written.is_err() {
        let _ = fs::remove_file(&staging_path);
    }
    written
}

/// `<name>.tmp` beside the file, which readers that pick files by extension skip.
fn staging_path(path: &Path) -> io::Result<PathBuf> {
    let mut file_name = path
        .file_name()
        .ok_or_else(|| io::Error::other(format!("{} names no file", path.display())))?
        .to_os_string();
    file_name.push(".tmp");
    Ok(path.with_file_name(file_name))
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::{PermissionsExt, symlink};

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
        symlink(&target, directory.path().join("desk-bounds.json.tmp"))?;

        write_atomically(&path, b"{}")?;

        assert_eq!(fs::read(&target)?, b"untouched");
        assert_eq!(fs::read(&path)?, b"{}");
        Ok(())
    }
}
