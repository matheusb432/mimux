//! Lists the files beneath a folder for its file-name index.
//!
//! In a Git work tree, Git lists the tracked files from its index, noting those changed in the
//! work tree, so untracked output beside them cannot crowd them out, however large. It then lists
//! the untracked files, reporting a folder that holds only untracked files as that folder alone.
//! A breadth-first walk lists those folders, or the whole folder outside a work tree, shallow
//! files first, within what is left of the bounds.

use std::{
    collections::{HashSet, VecDeque},
    ffi::{OsStr, OsString},
    path::{Component, Path, PathBuf},
    process::Command,
    time::{Duration, Instant},
};

use mimux_application::ports::FileListingBounds;
use mimux_models::files::file_name_index::{ListedFile, ListedFileOrigin};

use crate::child_process_log::{ChildProcessVerbosity, run_logged_stdout_within};

/// Bounds one Git listing's output, well past what the entry bound lets a listing keep.
const GIT_LISTING_BYTES_MAX: u64 = 32 * 1024 * 1024;

#[derive(Debug, Default)]
pub(crate) struct FileListing {
    pub(crate) files: Vec<ListedFile>,
    /// Whether the bounds stopped the listing before it read every entry within its depth.
    pub(crate) is_truncated: bool,
}

/// Lists files with the `git` on the `PATH`, adding `git_environment` to its environment.
#[derive(Clone, Debug, Default)]
pub(crate) struct FileLister {
    pub(crate) git_environment: Vec<(OsString, OsString)>,
}

impl FileLister {
    pub(crate) fn list_files(&self, root: &Path, bounds: FileListingBounds) -> FileListing {
        let mut budget = ListingBudget::new(bounds);
        let mut listing = FileListing::default();
        let mut untracked_folders = self
            .list_git_files(root, &mut budget, &mut listing)
            .unwrap_or_default();
        if listing.files.is_empty() && untracked_folders.is_empty() {
            // Outside a work tree, or in a folder Git ignores, nothing is known yet.
            untracked_folders.push(PathBuf::new());
        }
        walk_folders(root, untracked_folders, &mut budget, &mut listing);
        listing
    }

    /// Adds the files Git lists beneath `root` and returns the folders it reports wholly
    /// untracked, or nothing outside a work tree.
    fn list_git_files(
        &self,
        root: &Path,
        budget: &mut ListingBudget,
        listing: &mut FileListing,
    ) -> Option<Vec<PathBuf>> {
        let tracked = self.git_stdout(root, &["--cached", "--recurse-submodules"], budget)?;
        listing.is_truncated |= tracked.is_truncated;
        let changed = self
            .git_stdout(root, &["--modified"], budget)
            .map(|modified| git_listed_paths(&modified.stdout).collect::<HashSet<_>>())
            .unwrap_or_default();
        for path in git_listed_paths(&tracked.stdout) {
            if !budget.take_entry() {
                listing.is_truncated = true;
                return Some(Vec::new());
            }
            let origin = if changed.contains(&path) {
                ListedFileOrigin::Changed
            } else {
                ListedFileOrigin::Tracked
            };
            push_file(listing, path, origin, budget.depth_max);
        }
        let others = [
            "--others",
            "--exclude-standard",
            "--directory",
            "--no-empty-directory",
        ];
        let Some(untracked) = self.git_stdout(root, &others, budget) else {
            listing.is_truncated = true;
            return Some(Vec::new());
        };
        listing.is_truncated |= untracked.is_truncated;
        let mut folders = Vec::new();
        for path in git_listed_paths(&untracked.stdout) {
            if !budget.take_entry() {
                listing.is_truncated = true;
                break;
            }
            if path.as_os_str().as_encoded_bytes().ends_with(b"/") {
                // Git reports a `root` that holds only untracked files as `./`.
                folders.push(
                    path.components()
                        .filter(|component| *component != Component::CurDir)
                        .collect(),
                );
            } else {
                push_file(listing, path, ListedFileOrigin::Changed, budget.depth_max);
            }
        }
        Some(folders)
    }

    fn git_stdout(
        &self,
        root: &Path,
        selection: &[&str],
        budget: &ListingBudget,
    ) -> Option<GitListing> {
        let mut command = Command::new("git");
        command
            .args(["ls-files", "-z"])
            .args(selection)
            .current_dir(root)
            .env("GIT_OPTIONAL_LOCKS", "0")
            .envs(self.git_environment.iter().map(|(key, value)| (key, value)));
        let output = run_logged_stdout_within(
            &mut command,
            ChildProcessVerbosity::Debug,
            budget.time_left(),
            GIT_LISTING_BYTES_MAX,
        )
        .inspect_err(|error| tracing::debug!(%error, root = %root.display(), "git listing failed"))
        .ok()?;
        (output.success || output.is_truncated).then_some(GitListing {
            stdout: output.stdout,
            is_truncated: output.is_truncated,
        })
    }
}

struct GitListing {
    stdout: Vec<u8>,
    is_truncated: bool,
}

struct ListingBudget {
    entries_left: usize,
    deadline: Instant,
    depth_max: usize,
}

impl ListingBudget {
    fn new(bounds: FileListingBounds) -> Self {
        Self {
            entries_left: bounds.entries_max,
            deadline: Instant::now() + bounds.elapsed_max,
            depth_max: bounds.depth_max,
        }
    }

    fn take_entry(&mut self) -> bool {
        if self.entries_left == 0 || Instant::now() >= self.deadline {
            return false;
        }
        self.entries_left -= 1;
        true
    }

    fn time_left(&self) -> Duration {
        self.deadline.saturating_duration_since(Instant::now())
    }
}

/// The paths in `ls-files -z` output, each ending in a NUL; an unended last path, which a
/// truncated listing cuts, is left out.
fn git_listed_paths(stdout: &[u8]) -> impl Iterator<Item = PathBuf> {
    let ended = stdout
        .iter()
        .rposition(|&byte| byte == 0)
        .map_or(&[][..], |last| &stdout[..last]);
    ended
        .split(|&byte| byte == 0)
        .filter(|path| !path.is_empty())
        .filter_map(path_from_bytes)
}

#[cfg(unix)]
#[expect(
    clippy::unnecessary_wraps,
    reason = "matches other platforms, where a path must be UTF-8"
)]
fn path_from_bytes(bytes: &[u8]) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt as _;
    Some(PathBuf::from(OsStr::from_bytes(bytes)))
}

#[cfg(not(unix))]
fn path_from_bytes(bytes: &[u8]) -> Option<PathBuf> {
    std::str::from_utf8(bytes).ok().map(PathBuf::from)
}

fn push_file(
    listing: &mut FileListing,
    relative_path: PathBuf,
    origin: ListedFileOrigin,
    depth_max: usize,
) {
    if relative_path.components().count() <= depth_max {
        listing.files.push(ListedFile {
            relative_path,
            origin,
        });
    }
}

/// Lists the files in `folders`, paths beneath `root`, and their subfolders, shallower folders
/// first, leaving out hidden entries and what symlinks lead to.
fn walk_folders(
    root: &Path,
    mut folders: Vec<PathBuf>,
    budget: &mut ListingBudget,
    listing: &mut FileListing,
) {
    folders.sort_by_key(|folder| folder.components().count());
    let mut queue = VecDeque::from(folders);
    while let Some(folder) = queue.pop_front() {
        let Ok(entries) = std::fs::read_dir(root.join(&folder)) else {
            continue;
        };
        for entry in entries.flatten() {
            if !budget.take_entry() {
                listing.is_truncated = true;
                return;
            }
            let name = entry.file_name();
            if name.as_encoded_bytes().starts_with(b".") {
                continue;
            }
            let Ok(file_type) = entry.file_type() else {
                continue;
            };
            let path = folder.join(name);
            if file_type.is_dir() && path.components().count() < budget.depth_max {
                queue.push_back(path);
            } else if file_type.is_file() {
                push_file(listing, path, ListedFileOrigin::Walked, budget.depth_max);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    const BOUNDS: FileListingBounds = FileListingBounds {
        depth_max: 8,
        entries_max: 1_000,
        elapsed_max: Duration::from_secs(10),
    };

    fn lister() -> FileLister {
        FileLister {
            git_environment: [
                ("GIT_CONFIG_GLOBAL", "/dev/null"),
                ("GIT_CONFIG_NOSYSTEM", "1"),
            ]
            .map(|(key, value)| (key.into(), value.into()))
            .to_vec(),
        }
    }

    fn tree(files: &[&str]) -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        for file in files {
            let path = root.path().join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "").unwrap();
        }
        root
    }

    fn git(root: &Path, args: &[&str]) {
        let status = Command::new("git")
            .args(args)
            .current_dir(root)
            .envs(lister().git_environment)
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?}");
    }

    fn listed(listing: &FileListing) -> BTreeSet<(String, ListedFileOrigin)> {
        listing
            .files
            .iter()
            .map(|file| {
                (
                    file.relative_path.to_string_lossy().into_owned(),
                    file.origin,
                )
            })
            .collect()
    }

    #[test]
    fn work_trees_list_changed_tracked_and_walked_files_and_leave_ignored_ones_out() {
        use ListedFileOrigin::{Changed, Tracked, Walked};
        let root = tree(&[
            ".gitignore",
            "db/updates/add.sql",
            "db/updates/edited.sql",
            "db/updates/new.sql",
            "bin/Debug/add.sql",
            "logs/run.log",
            ".cache/add.sql",
        ]);
        std::fs::write(root.path().join(".gitignore"), "logs/\n").unwrap();
        git(root.path(), &["init", "--quiet"]);
        let tracked = [".gitignore", "db/updates/add.sql", "db/updates/edited.sql"];
        git(root.path(), &[&["add"][..], &tracked].concat());
        std::fs::write(root.path().join("db/updates/edited.sql"), "edited").unwrap();

        let listing = lister().list_files(root.path(), BOUNDS);

        assert!(!listing.is_truncated);
        assert_eq!(
            listed(&listing),
            BTreeSet::from([
                (".gitignore".to_owned(), Tracked),
                ("db/updates/add.sql".to_owned(), Tracked),
                ("db/updates/edited.sql".to_owned(), Changed),
                ("db/updates/new.sql".to_owned(), Changed),
                ("bin/Debug/add.sql".to_owned(), Walked),
                (".cache/add.sql".to_owned(), Walked),
            ])
        );
    }

    #[test]
    fn a_pane_in_a_wholly_untracked_folder_walks_it() {
        let root = tree(&["tracked.sql", "new/a.sql", "new/sub/b.sql"]);
        git(root.path(), &["init", "--quiet"]);
        git(root.path(), &["add", "tracked.sql"]);

        let listing = lister().list_files(&root.path().join("new"), BOUNDS);

        assert_eq!(
            listed(&listing),
            BTreeSet::from([
                ("a.sql".to_owned(), ListedFileOrigin::Walked),
                ("sub/b.sql".to_owned(), ListedFileOrigin::Walked),
            ])
        );
    }

    #[test]
    fn untracked_output_cannot_crowd_out_tracked_files() {
        let mut files = vec!["db/add.sql"];
        let output = (0..50)
            .map(|index| format!("aaa-output/{index}.dll"))
            .collect::<Vec<_>>();
        files.extend(output.iter().map(String::as_str));
        let root = tree(&files);
        git(root.path(), &["init", "--quiet"]);
        git(root.path(), &["add", "db/add.sql"]);
        let bounds = FileListingBounds {
            entries_max: 10,
            ..BOUNDS
        };

        let listing = lister().list_files(root.path(), bounds);

        assert!(listing.is_truncated);
        assert_eq!(listing.files[0].relative_path, Path::new("db/add.sql"));
        assert_eq!(
            listing.files.len(),
            9,
            "the tracked file, then the walk's files after the untracked folder's entry"
        );
    }

    #[test]
    fn other_folders_are_walked_shallow_files_first_without_hidden_entries_or_symlinks() {
        use ListedFileOrigin::Walked;
        let root = tree(&["add.sql", "a/b/c/deep.sql", ".hidden/x.sql", "a/one.sql"]);
        #[cfg(unix)]
        std::os::unix::fs::symlink(root.path().join("a"), root.path().join("link")).unwrap();

        let listing = lister().list_files(root.path(), BOUNDS);
        assert!(!listing.is_truncated);
        assert_eq!(
            listed(&listing),
            BTreeSet::from([
                ("add.sql".to_owned(), Walked),
                ("a/one.sql".to_owned(), Walked),
                ("a/b/c/deep.sql".to_owned(), Walked),
            ])
        );

        let shallow = FileListingBounds {
            depth_max: 2,
            ..BOUNDS
        };
        let listing = lister().list_files(root.path(), shallow);
        assert!(
            !listing.is_truncated,
            "depth is the listing's extent, not a stop"
        );
        assert_eq!(listing.files.len(), 2);

        let few = FileListingBounds {
            entries_max: 3,
            ..BOUNDS
        };
        let listing = lister().list_files(root.path(), few);
        assert!(listing.is_truncated);
        assert!(
            listing
                .files
                .iter()
                .all(|file| file.relative_path.components().count() == 1)
        );
    }

    #[test]
    fn listed_paths_leave_out_an_unended_last_path() {
        let paths = |stdout: &[u8]| git_listed_paths(stdout).collect::<Vec<_>>();
        assert_eq!(
            paths(b"a.sql\0db/b.sql\0"),
            [Path::new("a.sql"), Path::new("db/b.sql")]
        );
        assert_eq!(paths(b"a.sql\0db/b.s"), [Path::new("a.sql")]);
        assert_eq!(paths(b""), Vec::<PathBuf>::new());
    }
}
