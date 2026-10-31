//! What the session window's file viewer shows, independent of GTK: a path clicked in a tab's
//! terminal, as a file or as a folder's tree whose files open in the same viewer. A file read or
//! folder listing updates the viewer only while it still shows what asked for it.

use mimux_models::{HostSession, files::AbsoluteFilePath, terminal::TerminalPathKind};

use crate::{
    folder_tree::FolderTree, session_files::FolderListing, window_shell::tabs::NativeTabId,
};

/// A read that may update the viewer only while [`FileViewer::is_current`] holds.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FileRead {
    generation: u64,
    path: AbsoluteFilePath,
}

/// A listing that may update the viewer's tree only while it shows the tree that asked.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FolderLoad {
    opened: u64,
    folder: AbsoluteFilePath,
}

#[derive(Debug)]
pub enum ViewerRequest {
    Read(FileRead),
    List(FolderLoad),
}

#[derive(Debug, Default)]
pub struct FileViewer {
    generation: u64,
    opened: Option<Opened>,
}

#[derive(Debug)]
struct Opened {
    generation: u64,
    tab: NativeTabId,
    session: HostSession,
    tree: Option<FolderTree>,
    file: Option<FileRead>,
}

impl FileViewer {
    /// Shows `path`, which `tab`'s terminal showed for `session`, replacing whatever showed.
    pub fn open(
        &mut self,
        tab: NativeTabId,
        session: HostSession,
        path: AbsoluteFilePath,
        kind: TerminalPathKind,
    ) -> ViewerRequest {
        let generation = self.next_generation();
        let (tree, file, request) = match kind {
            TerminalPathKind::File => {
                let read = FileRead { generation, path };
                (None, Some(read.clone()), ViewerRequest::Read(read))
            }
            TerminalPathKind::Directory => {
                let load = FolderLoad {
                    opened: generation,
                    folder: path.clone(),
                };
                (Some(FolderTree::new(path)), None, ViewerRequest::List(load))
            }
        };
        self.opened = Some(Opened {
            generation,
            tab,
            session,
            tree,
            file,
        });
        request
    }

    /// Opens a file of the shown tree or a file a shown document links to.
    pub fn select_file(&mut self, path: AbsoluteFilePath) -> Option<FileRead> {
        let generation = self.next_generation();
        let opened = self.opened.as_mut()?;
        let read = FileRead { generation, path };
        opened.file = Some(read.clone());
        Some(read)
    }

    /// Opens or closes a folder of the shown tree; returns the listing to read, if any.
    pub fn toggle_folder(&mut self, folder: &AbsoluteFilePath) -> Option<FolderLoad> {
        let opened = self.opened.as_mut()?;
        let folder = opened.tree.as_mut()?.toggle(folder)?;
        Some(FolderLoad {
            opened: opened.generation,
            folder,
        })
    }

    /// Takes a listing; returns whether the shown tree changed.
    pub fn folder_listed(
        &mut self,
        load: &FolderLoad,
        listing: Result<FolderListing, String>,
    ) -> bool {
        self.opened
            .as_mut()
            .filter(|opened| opened.generation == load.opened)
            .and_then(|opened| opened.tree.as_mut())
            .is_some_and(|tree| tree.listed(&load.folder, listing))
    }

    #[must_use]
    pub fn is_current(&self, read: &FileRead) -> bool {
        self.opened
            .as_ref()
            .is_some_and(|opened| opened.file.as_ref() == Some(read))
    }

    /// Returns from a file to the tree it opened from; false when there is none.
    pub fn back(&mut self) -> bool {
        match self.opened.as_mut() {
            Some(opened) if opened.tree.is_some() && opened.file.is_some() => {
                opened.file = None;
                true
            }
            _ => false,
        }
    }

    /// Returns whether the viewer was open.
    pub fn close(&mut self) -> bool {
        self.opened.take().is_some()
    }

    /// Closes the viewer unless `shown` is the tab it opened from; returns whether it closed.
    pub fn follow_tab(&mut self, shown: Option<NativeTabId>) -> bool {
        if self
            .opened
            .as_ref()
            .is_some_and(|opened| Some(opened.tab) != shown)
        {
            return self.close();
        }
        false
    }

    #[must_use]
    pub fn session(&self) -> Option<&HostSession> {
        self.opened.as_ref().map(|opened| &opened.session)
    }

    /// The shown file, or `None` while the tree or nothing shows.
    #[must_use]
    pub fn file(&self) -> Option<&AbsoluteFilePath> {
        self.opened
            .as_ref()
            .and_then(|opened| opened.file.as_ref())
            .map(FileRead::path)
    }

    #[must_use]
    pub fn tree(&self) -> Option<&FolderTree> {
        self.opened.as_ref().and_then(|opened| opened.tree.as_ref())
    }

    fn next_generation(&mut self) -> u64 {
        self.generation = self.generation.wrapping_add(1);
        self.generation
    }
}

impl FileRead {
    #[must_use]
    pub const fn path(&self) -> &AbsoluteFilePath {
        &self.path
    }
}

impl FolderLoad {
    #[must_use]
    pub const fn folder(&self) -> &AbsoluteFilePath {
        &self.folder
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::SessionName;

    use super::*;
    use crate::session_files::FolderEntry;

    fn path(name: &str) -> AbsoluteFilePath {
        AbsoluteFilePath::try_new(format!("/invented/{name}")).unwrap()
    }

    fn session() -> HostSession {
        HostSession::local(SessionName::try_new("atlas".to_owned()).unwrap())
    }

    fn read(request: ViewerRequest) -> FileRead {
        match request {
            ViewerRequest::Read(read) => Some(read),
            ViewerRequest::List(_) => None,
        }
        .unwrap()
    }

    fn load(request: ViewerRequest) -> FolderLoad {
        match request {
            ViewerRequest::List(load) => Some(load),
            ViewerRequest::Read(_) => None,
        }
        .unwrap()
    }

    #[test]
    fn a_late_read_cannot_replace_a_later_file_or_a_closed_viewer() {
        let tab = NativeTabId::for_tests(1);
        let mut viewer = FileViewer::default();
        let first = read(viewer.open(tab, session(), path("a.md"), TerminalPathKind::File));
        let linked = viewer.select_file(path("b.md")).unwrap();
        assert!(!viewer.is_current(&first));
        assert!(viewer.is_current(&linked));
        assert!(!viewer.back());
        let again = read(viewer.open(tab, session(), path("b.md"), TerminalPathKind::File));
        assert!(!viewer.is_current(&linked));
        assert!(viewer.close());
        assert!(!viewer.is_current(&again));
        assert!(viewer.select_file(path("c.md")).is_none());
    }

    #[test]
    fn files_from_a_tree_return_to_it_and_listings_reach_only_their_tree() {
        let tab = NativeTabId::for_tests(1);
        let mut viewer = FileViewer::default();
        let root = path("tests");
        let first = load(viewer.open(tab, session(), root.clone(), TerminalPathKind::Directory));
        assert_eq!(first.folder(), &root);
        let second = load(viewer.open(tab, session(), root.clone(), TerminalPathKind::Directory));
        let listing = FolderListing {
            entries: vec![FolderEntry {
                name: "rows.rs".to_owned(),
                kind: TerminalPathKind::File,
                size_bytes: Some(4),
            }],
            truncated: false,
        };
        assert!(!viewer.folder_listed(&first, Ok(listing.clone())));
        assert!(viewer.folder_listed(&second, Ok(listing)));
        let file = viewer.select_file(path("tests/rows.rs")).unwrap();
        assert_eq!(viewer.file(), Some(file.path()));
        assert!(viewer.back());
        assert!(!viewer.is_current(&file));
        assert_eq!(viewer.file(), None);
        assert_eq!(viewer.tree().unwrap().rows().len(), 1);
    }

    #[test]
    fn showing_another_tab_closes_the_viewer() {
        let mut viewer = FileViewer::default();
        viewer.open(
            NativeTabId::for_tests(1),
            session(),
            path("a.md"),
            TerminalPathKind::File,
        );
        assert!(!viewer.follow_tab(Some(NativeTabId::for_tests(1))));
        assert!(viewer.follow_tab(Some(NativeTabId::for_tests(2))));
        assert!(viewer.session().is_none());
        assert!(!viewer.follow_tab(None));
    }
}
