use std::{collections::HashSet, ffi::OsString, fs, io, os::unix::fs::symlink, path::Path};

/// Ghostty reads the import from its own directory; linking Mimux's would form a cycle.
const UNLINKED: [&str; 2] = ["ghostty", "mimux"];
const ENTRIES_MAX: usize = 4096;

/// Links each entry of the user's configuration home into the renderer's, so GTK styling,
/// fontconfig, and dconf apply while Ghostty reads the imported configuration.
/// Entries the renderer created itself stay untouched.
pub(super) fn mirror(user: &Path, renderer: &Path) -> io::Result<()> {
    fs::create_dir_all(renderer)?;
    if user.canonicalize().ok() == Some(renderer.canonicalize()?) {
        return Ok(());
    }
    let mut linked = HashSet::<OsString>::new();
    for entry in fs::read_dir(user)?.take(ENTRIES_MAX) {
        let entry = entry?;
        let name = entry.file_name();
        if UNLINKED.iter().any(|unlinked| name == *unlinked) {
            continue;
        }
        let target = entry.path();
        let link = renderer.join(&name);
        match fs::symlink_metadata(&link) {
            Ok(metadata) if metadata.file_type().is_symlink() => {
                if fs::read_link(&link)? != target {
                    fs::remove_file(&link)?;
                    symlink(&target, &link)?;
                }
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => symlink(&target, &link)?,
            Err(error) => return Err(error),
        }
        linked.insert(name);
    }
    for entry in fs::read_dir(renderer)? {
        let entry = entry?;
        if entry.file_type()?.is_symlink() && !linked.contains(&entry.file_name()) {
            fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mirror_links_user_entries_except_ghostty_and_mimux() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let user = root.path().join("user");
        let renderer = root.path().join("renderer");
        for directory in ["gtk-4.0", "fontconfig", "ghostty", "mimux", "retired"] {
            fs::create_dir_all(user.join(directory))?;
        }
        fs::write(user.join("user-dirs.dirs"), "")?;
        fs::create_dir_all(renderer.join("ghostty"))?;
        mirror(&user, &renderer)?;
        for name in ["gtk-4.0", "fontconfig", "user-dirs.dirs", "retired"] {
            assert_eq!(
                fs::read_link(renderer.join(name))?,
                user.join(name),
                "{name}"
            );
        }
        for name in ["ghostty", "mimux"] {
            assert!(
                !fs::symlink_metadata(renderer.join(name))
                    .is_ok_and(|metadata| metadata.file_type().is_symlink()),
                "{name}"
            );
        }

        fs::remove_dir(user.join("retired"))?;
        fs::remove_file(renderer.join("fontconfig"))?;
        symlink(root.path(), renderer.join("fontconfig"))?;
        fs::create_dir(renderer.join("gtk-3.0"))?;
        mirror(&user, &renderer)?;
        assert!(fs::symlink_metadata(renderer.join("retired")).is_err());
        assert_eq!(
            fs::read_link(renderer.join("fontconfig"))?,
            user.join("fontconfig")
        );
        assert!(renderer.join("gtk-3.0").is_dir());
        assert!(renderer.join("ghostty").is_dir());

        mirror(&renderer, &renderer)?;
        assert_eq!(
            fs::read_link(renderer.join("gtk-4.0"))?,
            user.join("gtk-4.0")
        );
        Ok(())
    }
}
