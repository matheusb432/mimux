//! Replaces files whole, so a reader or a crash finds the previous contents or the new ones.

use std::{
    fs,
    io::{self, Write as _},
    path::Path,
};

/// Writes `contents` to `path`, creating its directory, unless the file already holds them.
pub fn write_if_changed(path: &Path, contents: &[u8]) -> io::Result<()> {
    if fs::read(path).is_ok_and(|existing| existing == contents) {
        return Ok(());
    }
    replace(path, contents)
}

/// Writes `contents` to a new file beside `path`, creating its directory, and moves it over
/// `path`.
pub fn replace(path: &Path, contents: &[u8]) -> io::Result<()> {
    let directory = path
        .parent()
        .ok_or_else(|| io::Error::other(format!("`{}` has no parent", path.display())))?;
    fs::create_dir_all(directory)?;
    let mut temporary = tempfile::NamedTempFile::new_in(directory)?;
    temporary.write_all(contents)?;
    temporary.as_file().sync_all()?;
    temporary.persist(path).map_err(|error| error.error)?;
    Ok(())
}
