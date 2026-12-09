//! Recognizes files that Syncthing leaves in synchronized task directories, so that task, note,
//! and search scans never read them as authored files.

use std::path::Path;

const CONFLICT_MARKER: &str = ".sync-conflict-";
const DEVICE_LEN_MAX: usize = 16;

/// A conflict copy named `<stem>.sync-conflict-<YYYYMMDD>-<HHMMSS>-<DEVICE>[.<extension>]`,
/// which holds the losing side of concurrent edits to `<stem>[.<extension>]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SyncConflictName<'name> {
    stem: &'name str,
    extension: Option<&'name str>,
    device: &'name str,
}

impl<'name> SyncConflictName<'name> {
    pub(crate) fn parse(file_name: &'name str) -> Option<Self> {
        let (stem, rest) = file_name.split_once(CONFLICT_MARKER)?;
        let (date, rest) = rest.split_at_checked(8)?;
        let rest = rest.strip_prefix('-')?;
        let (time, rest) = rest.split_at_checked(6)?;
        let rest = rest.strip_prefix('-')?;
        let (device, extension) = match rest.split_once('.') {
            Some((device, extension)) => (device, Some(extension)),
            None => (rest, None),
        };
        let digits = |value: &str| value.bytes().all(|byte| byte.is_ascii_digit());
        let device_valid = (1..=DEVICE_LEN_MAX).contains(&device.len())
            && device
                .bytes()
                .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit());
        (!stem.is_empty() && digits(date) && digits(time) && device_valid).then_some(Self {
            stem,
            extension,
            device,
        })
    }

    /// Returns the name of the file this copy conflicted with.
    pub(crate) fn original_name(&self) -> String {
        match self.extension {
            Some(extension) => format!("{}.{extension}", self.stem),
            None => self.stem.to_string(),
        }
    }

    /// Returns the short ID of the device whose edit lost the conflict.
    pub(crate) fn device(&self) -> &'name str {
        self.device
    }
}

/// Reports Markdown files other than sync artifacts, which task, note, and search scans read.
pub(crate) fn is_markdown_note(path: &Path) -> bool {
    path.extension().is_some_and(|extension| extension == "md") && !is_sync_artifact(path)
}

/// Reports conflict copies and in-progress downloads, which are never task or note files.
fn is_sync_artifact(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| is_sync_temporary(name) || name.contains(CONFLICT_MARKER))
}

/// Syncthing downloads into `.syncthing.<name>.tmp` on Unix and `~syncthing~<name>.tmp` on
/// Windows, then renames the finished file into place.
pub(crate) fn is_sync_temporary(file_name: &str) -> bool {
    (file_name.starts_with(".syncthing.") || file_name.starts_with("~syncthing~"))
        && Path::new(file_name)
            .extension()
            .is_some_and(|extension| extension == "tmp")
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{SyncConflictName, is_sync_artifact};

    #[test]
    fn conflict_copies_name_their_original_file_and_device() {
        let copy =
            SyncConflictName::parse("FOO-0001.sync-conflict-20261024-153012-ABCDEF7.md").unwrap();
        assert_eq!(copy.original_name(), "FOO-0001.md");
        assert_eq!(copy.device(), "ABCDEF7");

        let plan =
            SyncConflictName::parse("FOO-0001.plan.sync-conflict-20261024-153012-ABCDEF7.md")
                .unwrap();
        assert_eq!(plan.original_name(), "FOO-0001.plan.md");

        let bare = SyncConflictName::parse("notes.sync-conflict-20261024-153012-ABCDEF7").unwrap();
        assert_eq!(bare.original_name(), "notes");
    }

    #[test]
    fn names_without_the_full_conflict_suffix_are_not_conflict_copies() {
        for name in [
            "FOO-0001.md",
            "FOO-0001.sync-conflict-2026102-153012-ABCDEF7.md",
            "FOO-0001.sync-conflict-20261024-15301-ABCDEF7.md",
            "FOO-0001.sync-conflict-20261024-153012-.md",
            "FOO-0001.sync-conflict-20261024-153012-abcdef7.md",
            ".sync-conflict-20261024-153012-ABCDEF7.md",
        ] {
            assert_eq!(SyncConflictName::parse(name), None, "{name}");
        }
    }

    #[test]
    fn conflict_copies_and_downloads_are_artifacts_but_task_files_are_not() {
        for name in [
            "FOO-0001.sync-conflict-20261024-153012-ABCDEF7.md",
            ".syncthing.FOO-0001.md.tmp",
            "~syncthing~FOO-0001.md.tmp",
        ] {
            assert!(is_sync_artifact(&Path::new("/tasks").join(name)), "{name}");
        }
        for name in [
            "FOO-0001.md",
            "FOO-0001.plan.md",
            "syncthing.md",
            ".syncthing.md",
        ] {
            assert!(!is_sync_artifact(&Path::new("/tasks").join(name)), "{name}");
        }
    }
}
