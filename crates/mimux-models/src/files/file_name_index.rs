//! The files beneath a folder by name, which find a file a terminal names without its folder.

use std::{
    cmp::Ordering,
    collections::HashMap,
    ffi::OsString,
    path::{Path, PathBuf},
};

use super::FilePathSuffix;

/// How a listing knows a file, in rank order: files sharing a name rank one being worked on
/// first, then one Git tracks, then one a walk found, as build output that copies sources is.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum ListedFileOrigin {
    /// Git tracks the file and its copy in the work tree differs from the index, or Git lists it
    /// untracked in a folder that holds tracked files.
    Changed,
    /// Git tracks the file unchanged.
    Tracked,
    /// A walk found the file, outside a Git work tree or in a folder holding only untracked files.
    Walked,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ListedFile {
    /// The file's path beneath the listed folder.
    pub relative_path: PathBuf,
    pub origin: ListedFileOrigin,
}

/// A folder's listed files, keyed by file name so a lookup reads only the files sharing its name.
#[derive(Debug, Default)]
pub struct FileNameIndex {
    files: Vec<ListedFile>,
    file_positions_by_name: HashMap<OsString, Vec<usize>>,
}

impl FileNameIndex {
    #[must_use]
    pub fn new(files: Vec<ListedFile>) -> Self {
        let mut file_positions_by_name = HashMap::<OsString, Vec<usize>>::new();
        for (position, file) in files.iter().enumerate() {
            if let Some(name) = file.relative_path.file_name() {
                file_positions_by_name
                    .entry(name.to_owned())
                    .or_default()
                    .push(position);
            }
        }
        Self {
            files,
            file_positions_by_name,
        }
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.files.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// The listed files whose path ends with `suffix`.
    pub fn matches<'index, 'suffix>(
        &'index self,
        suffix: &'suffix FilePathSuffix,
    ) -> impl Iterator<Item = &'index ListedFile> + use<'index, 'suffix> {
        let suffix = suffix.as_path();
        suffix
            .file_name()
            .and_then(|name| self.file_positions_by_name.get(name))
            .into_iter()
            .flatten()
            .map(|&position| &self.files[position])
            .filter(move |file| file.relative_path.ends_with(suffix))
    }
}

#[derive(Debug, Eq, PartialEq)]
pub enum FileNameMatch<'file> {
    /// The path beneath the listed folder of the file ranking above every other match.
    Found(&'file Path),
    /// More than one file shares the first rank.
    Ambiguous,
    Missing,
}

impl<'file> FileNameMatch<'file> {
    /// The file among `matches` that ranks first by origin and then by lying fewer folders down,
    /// since copies in build output and fixtures nest below their sources.
    pub fn from_matches(matches: impl IntoIterator<Item = &'file ListedFile>) -> Self {
        let mut best: Option<(FileRank, &Path)> = None;
        let mut is_tied = false;
        for file in matches {
            let rank = FileRank {
                origin: file.origin,
                depth: file.relative_path.components().count(),
            };
            match best.map(|(best_rank, _)| rank.cmp(&best_rank)) {
                None | Some(Ordering::Less) => {
                    best = Some((rank, &file.relative_path));
                    is_tied = false;
                }
                Some(Ordering::Equal) => is_tied = true,
                Some(Ordering::Greater) => {}
            }
        }
        match best {
            None => Self::Missing,
            Some(_) if is_tied => Self::Ambiguous,
            Some((_, path)) => Self::Found(path),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct FileRank {
    origin: ListedFileOrigin,
    depth: usize,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn index(files: &[(&str, ListedFileOrigin)]) -> FileNameIndex {
        FileNameIndex::new(
            files
                .iter()
                .map(|&(path, origin)| ListedFile {
                    relative_path: path.into(),
                    origin,
                })
                .collect(),
        )
    }

    fn find<'index>(index: &'index FileNameIndex, suffix: &str) -> FileNameMatch<'index> {
        let suffix = FilePathSuffix::try_new(suffix.into()).unwrap();
        let matches = index.matches(&suffix).collect::<Vec<_>>();
        FileNameMatch::from_matches(matches)
    }

    #[test]
    fn names_and_trailing_folders_pick_files() {
        use ListedFileOrigin::Tracked;
        let index = index(&[
            ("db/updates/add.sql", Tracked),
            ("db/add.sql.bak", Tracked),
            ("docs/updates.md", Tracked),
        ]);
        let found = FileNameMatch::Found(Path::new("db/updates/add.sql"));
        assert_eq!(find(&index, "add.sql"), found);
        assert_eq!(find(&index, "updates/add.sql"), found);
        assert_eq!(find(&index, "docs/add.sql"), FileNameMatch::Missing);
        assert_eq!(find(&index, "updates"), FileNameMatch::Missing);
    }

    #[test]
    fn files_being_worked_on_outrank_tracked_ones_and_tracked_ones_build_copies() {
        use ListedFileOrigin::{Changed, Tracked, Walked};
        let index = index(&[
            ("benches/listing.rs", Tracked),
            ("crates/infra/src/fs/listing.rs", Changed),
            ("bin/add.sql", Walked),
            ("db/updates/add.sql", Tracked),
        ]);
        assert_eq!(
            find(&index, "listing.rs"),
            FileNameMatch::Found(Path::new("crates/infra/src/fs/listing.rs"))
        );
        assert_eq!(
            find(&index, "add.sql"),
            FileNameMatch::Found(Path::new("db/updates/add.sql"))
        );
    }

    #[test]
    fn shallower_files_break_ties_and_files_tied_for_first_leave_the_name_ambiguous() {
        use ListedFileOrigin::{Tracked, Walked};
        let index = index(&[
            ("bin/Debug/db/new.sql", Walked),
            ("db/new.sql", Walked),
            ("src/a/mod.rs", Tracked),
            ("src/b/mod.rs", Tracked),
            ("src/b/deep/mod.rs", Tracked),
        ]);
        assert_eq!(
            find(&index, "new.sql"),
            FileNameMatch::Found(Path::new("db/new.sql"))
        );
        assert_eq!(find(&index, "mod.rs"), FileNameMatch::Ambiguous);
        assert_eq!(
            find(&index, "a/mod.rs"),
            FileNameMatch::Found(Path::new("src/a/mod.rs"))
        );
    }
}
