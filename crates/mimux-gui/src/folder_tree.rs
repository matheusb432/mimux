//! A folder's tree as the file viewer shows it, after the MUX-0294 Tree pick: the clicked folder's
//! entries at the top level, and a subfolder that opens lists its own entries beneath it, read
//! once when it first opens.

use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

use mimux_models::{files::AbsoluteFilePath, terminal::TerminalPathKind};

use crate::session_files::{FolderEntry, FolderListing};

#[derive(Debug)]
pub struct FolderTree {
    root: AbsoluteFilePath,
    folders: HashMap<String, FolderState>,
    expanded: HashSet<String>,
}

#[derive(Debug)]
enum FolderState {
    Listing,
    Listed(FolderListing),
    Failed(String),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TreeRow {
    Entry {
        depth: u16,
        path: AbsoluteFilePath,
        entry: FolderEntry,
        expanded: bool,
    },
    /// Stands for a folder's entries while they are not shown.
    Note { depth: u16, note: TreeNote },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TreeNote {
    Listing,
    Empty,
    Failed(String),
    /// The folder holds more entries than it lists.
    Truncated,
}

impl FolderTree {
    /// A tree rooted at `root`, whose listing the caller reads next.
    #[must_use]
    pub fn new(root: AbsoluteFilePath) -> Self {
        let folders = HashMap::from([(root.as_str().to_owned(), FolderState::Listing)]);
        Self {
            root,
            folders,
            expanded: HashSet::new(),
        }
    }

    #[must_use]
    pub const fn root(&self) -> &AbsoluteFilePath {
        &self.root
    }

    /// Opens or closes a subfolder; returns the folder to list when it opens without a listing,
    /// including one whose last listing failed.
    pub fn toggle(&mut self, folder: &AbsoluteFilePath) -> Option<AbsoluteFilePath> {
        if self.expanded.remove(folder.as_str()) {
            return None;
        }
        self.expanded.insert(folder.as_str().to_owned());
        match self.folders.get(folder.as_str()) {
            Some(FolderState::Listing | FolderState::Listed(_)) => None,
            Some(FolderState::Failed(_)) | None => {
                self.folders
                    .insert(folder.as_str().to_owned(), FolderState::Listing);
                Some(folder.clone())
            }
        }
    }

    /// Takes the listing of a folder this tree asked for; returns whether the rows changed.
    pub fn listed(
        &mut self,
        folder: &AbsoluteFilePath,
        listing: Result<FolderListing, String>,
    ) -> bool {
        let Some(state) = self.folders.get_mut(folder.as_str()) else {
            return false;
        };
        if !matches!(state, FolderState::Listing) {
            return false;
        }
        *state = match listing {
            Ok(listing) => FolderState::Listed(listing),
            Err(message) => FolderState::Failed(message),
        };
        true
    }

    /// The rows the tree shows, depth first in each listing's order.
    #[must_use]
    pub fn rows(&self) -> Vec<TreeRow> {
        let mut rows = Vec::new();
        self.push_rows(&self.root, 0, &mut rows);
        rows
    }

    fn push_rows(&self, folder: &AbsoluteFilePath, depth: u16, rows: &mut Vec<TreeRow>) {
        let note = |note| TreeRow::Note { depth, note };
        let listing = match self.folders.get(folder.as_str()) {
            None | Some(FolderState::Listing) => return rows.push(note(TreeNote::Listing)),
            Some(FolderState::Failed(message)) => {
                return rows.push(note(TreeNote::Failed(message.clone())));
            }
            Some(FolderState::Listed(listing)) => listing,
        };
        if listing.entries.is_empty() {
            rows.push(note(TreeNote::Empty));
        }
        for entry in &listing.entries {
            let Some(path) = child_path(folder, &entry.name) else {
                continue;
            };
            let expanded =
                entry.kind == TerminalPathKind::Directory && self.expanded.contains(path.as_str());
            rows.push(TreeRow::Entry {
                depth,
                path: path.clone(),
                entry: entry.clone(),
                expanded,
            });
            if expanded {
                self.push_rows(&path, depth.saturating_add(1), rows);
            }
        }
        if listing.truncated {
            rows.push(note(TreeNote::Truncated));
        }
    }
}

fn child_path(folder: &AbsoluteFilePath, name: &str) -> Option<AbsoluteFilePath> {
    let path = Path::new(folder.as_str()).join(name).to_str()?.to_owned();
    AbsoluteFilePath::try_new(path).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(path: &str) -> AbsoluteFilePath {
        AbsoluteFilePath::try_new(path.to_owned()).unwrap()
    }

    fn listing(entries: &[(&str, TerminalPathKind)]) -> FolderListing {
        FolderListing {
            entries: entries
                .iter()
                .map(|(name, kind)| FolderEntry {
                    name: (*name).to_owned(),
                    kind: *kind,
                    size_bytes: None,
                })
                .collect(),
            truncated: false,
        }
    }

    fn shown(tree: &FolderTree) -> Vec<String> {
        tree.rows()
            .into_iter()
            .map(|row| match row {
                TreeRow::Entry {
                    depth,
                    entry,
                    expanded,
                    ..
                } => format!(
                    "{depth}{}{}",
                    if expanded { "v " } else { "  " },
                    entry.name
                ),
                TreeRow::Note { depth, note } => format!("{depth} {note:?}"),
            })
            .collect()
    }

    #[test]
    fn subfolders_list_beneath_themselves_once_and_close_again() {
        use TerminalPathKind::{Directory, File};
        let mut tree = FolderTree::new(path("/srv/tests"));
        assert_eq!(shown(&tree), ["0 Listing"]);
        assert!(tree.listed(
            &path("/srv/tests"),
            Ok(listing(&[("fixtures", Directory), ("rows.rs", File)]))
        ));
        let fixtures = path("/srv/tests/fixtures");
        assert_eq!(tree.toggle(&fixtures), Some(fixtures.clone()));
        assert_eq!(shown(&tree), ["0v fixtures", "1 Listing", "0  rows.rs"]);
        assert!(tree.listed(&fixtures, Ok(listing(&[("a.csv", File)]))));
        assert_eq!(shown(&tree), ["0v fixtures", "1  a.csv", "0  rows.rs"]);
        assert_eq!(tree.toggle(&fixtures), None);
        assert_eq!(shown(&tree), ["0  fixtures", "0  rows.rs"]);
        assert_eq!(tree.toggle(&fixtures), None);
        assert_eq!(shown(&tree).len(), 3);
        assert!(!tree.listed(&fixtures, Ok(listing(&[]))));
    }

    #[test]
    fn failed_folders_list_again_when_reopened_and_notes_mark_empty_or_cut_listings() {
        let mut tree = FolderTree::new(path("/srv"));
        assert!(tree.listed(
            &path("/srv"),
            Ok(listing(&[("gone", TerminalPathKind::Directory)]))
        ));
        let gone = path("/srv/gone");
        tree.toggle(&gone);
        assert!(tree.listed(&gone, Err("missing".to_owned())));
        assert_eq!(shown(&tree), ["0v gone", "1 Failed(\"missing\")"]);
        tree.toggle(&gone);
        assert_eq!(tree.toggle(&gone), Some(gone.clone()));
        let mut cut = listing(&[]);
        cut.truncated = true;
        assert!(tree.listed(&gone, Ok(cut)));
        assert_eq!(shown(&tree), ["0v gone", "1 Empty", "1 Truncated"]);
        assert!(!tree.listed(&path("/elsewhere"), Ok(listing(&[]))));
    }
}
