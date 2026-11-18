//! What the session window's file viewer shows, independent of GTK: a path clicked in a tab's
//! terminal, as a file or as a folder's tree whose files open in the same viewer, and what the
//! shown file's header says, such as Open in app bringing it from another host. A file read,
//! folder listing, or copy updates the viewer only while it still shows what asked for it.

use mimux_models::{HostSession, RemoteHost, files::AbsoluteFilePath, terminal::TerminalPathKind};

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

/// Open in app bringing the shown file from its session's host, which may update the viewer only
/// while that file still shows.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FileCopy {
    read: FileRead,
    host: RemoteHost,
}

/// What the shown file's header says beyond its preview.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum FileNotice {
    /// Open in app is bringing the file from this host.
    Copying(RemoteHost),
    /// Why bringing or opening the file, or a link it holds, failed.
    Failed(String),
}

/// Where Ctrl+right-click on a terminal path shows its folder: the folder holding a file, or a
/// folder itself.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum FolderOpening {
    /// The desktop's file manager on the folder holding this machine's file, with the file
    /// selected.
    RevealFile(AbsoluteFilePath),
    /// This machine's folder in its default application.
    OpenFolder(AbsoluteFilePath),
    /// The viewer, since the desktop opens no folder of another host: the folder holding a file
    /// as a tree, or the file itself when its folder's path cannot be told.
    Viewer {
        path: AbsoluteFilePath,
        kind: TerminalPathKind,
    },
}

impl FolderOpening {
    /// Where `path`, which a terminal of `session` showed, opens its folder.
    #[must_use]
    pub fn for_path(session: &HostSession, path: AbsoluteFilePath, kind: TerminalPathKind) -> Self {
        match (session.host(), kind) {
            (None, TerminalPathKind::File) => Self::RevealFile(path),
            (None, TerminalPathKind::Directory) => Self::OpenFolder(path),
            (Some(_), TerminalPathKind::Directory) => Self::Viewer { path, kind },
            (Some(_), TerminalPathKind::File) => match parent_folder(&path) {
                Some(folder) => Self::Viewer {
                    path: folder,
                    kind: TerminalPathKind::Directory,
                },
                None => Self::Viewer { path, kind },
            },
        }
    }
}

fn parent_folder(path: &AbsoluteFilePath) -> Option<AbsoluteFilePath> {
    let parent = path.as_path().parent()?.to_str()?;
    AbsoluteFilePath::try_new(parent.to_owned()).ok()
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
    file: Option<ShownFile>,
}

#[derive(Debug)]
struct ShownFile {
    read: FileRead,
    notice: Option<FileNotice>,
}

impl ShownFile {
    const fn new(read: FileRead) -> Self {
        Self { read, notice: None }
    }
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
                (
                    None,
                    Some(ShownFile::new(read.clone())),
                    ViewerRequest::Read(read),
                )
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
        opened.file = Some(ShownFile::new(read.clone()));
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
        self.shown_read() == Some(read)
    }

    /// The shown file's read, which an action on the file names so its result reaches only it.
    #[must_use]
    pub fn shown_read(&self) -> Option<&FileRead> {
        let file = self.opened.as_ref()?.file.as_ref()?;
        Some(&file.read)
    }

    /// Starts bringing the shown file from its session's host for Open in app; `None` while no
    /// file of another host shows or a copy of it already runs.
    pub fn begin_copy(&mut self) -> Option<FileCopy> {
        let opened = self.opened.as_mut()?;
        let host = opened.session.host()?.clone();
        let file = opened.file.as_mut()?;
        if matches!(file.notice, Some(FileNotice::Copying(_))) {
            return None;
        }
        file.notice = Some(FileNotice::Copying(host.clone()));
        Some(FileCopy {
            read: file.read.clone(),
            host,
        })
    }

    /// Ends `copy`, with why it failed or without; returns whether its file still shows, so a
    /// finished copy should open.
    pub fn copy_finished(&mut self, copy: &FileCopy, failure: Option<String>) -> bool {
        let Some(file) = self.shown_file(&copy.read) else {
            return false;
        };
        file.notice = failure.map(FileNotice::Failed);
        true
    }

    /// Says why acting on `read`'s file failed, while that file still shows.
    pub fn file_failed(&mut self, read: &FileRead, message: String) {
        if let Some(file) = self.shown_file(read) {
            file.notice = Some(FileNotice::Failed(message));
        }
    }

    #[must_use]
    pub fn file_notice(&self) -> Option<&FileNotice> {
        self.opened.as_ref()?.file.as_ref()?.notice.as_ref()
    }

    /// Whether Open in app is bringing the shown file from its host.
    #[must_use]
    pub fn copying(&self) -> bool {
        matches!(self.file_notice(), Some(FileNotice::Copying(_)))
    }

    fn shown_file(&mut self, read: &FileRead) -> Option<&mut ShownFile> {
        self.opened
            .as_mut()?
            .file
            .as_mut()
            .filter(|file| file.read == *read)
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
        self.shown_read().map(FileRead::path)
    }

    #[must_use]
    pub fn tree(&self) -> Option<&FolderTree> {
        self.opened.as_ref().and_then(|opened| opened.tree.as_ref())
    }

    /// The folder a shell opened from the card starts in, the shown file's or else the tree's,
    /// with the session whose machine holds it.
    #[must_use]
    pub fn shell_folder(&self) -> Option<(HostSession, AbsoluteFilePath)> {
        let opened = self.opened.as_ref()?;
        let folder = match self.file() {
            Some(file) => parent_folder(file)?,
            None => opened.tree.as_ref()?.root().clone(),
        };
        Some((opened.session.clone(), folder))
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

impl FileCopy {
    #[must_use]
    pub const fn host(&self) -> &RemoteHost {
        &self.host
    }

    #[must_use]
    pub const fn path(&self) -> &AbsoluteFilePath {
        self.read.path()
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

    fn notebook() -> RemoteHost {
        RemoteHost::try_new("notebook".to_owned()).unwrap()
    }

    #[test]
    fn a_shell_starts_in_the_shown_files_folder_or_else_the_trees() {
        let tab = NativeTabId::for_tests(1);
        let mut viewer = FileViewer::default();
        assert_eq!(viewer.shell_folder(), None);
        viewer.open(tab, session(), path("notes/a.md"), TerminalPathKind::File);
        assert_eq!(viewer.shell_folder(), Some((session(), path("notes"))));
        viewer.open(tab, session(), path("tests"), TerminalPathKind::Directory);
        assert_eq!(viewer.shell_folder(), Some((session(), path("tests"))));
        viewer.select_file(path("tests/deep/rows.rs")).unwrap();
        assert_eq!(viewer.shell_folder(), Some((session(), path("tests/deep"))));
        assert!(viewer.back());
        assert_eq!(viewer.shell_folder(), Some((session(), path("tests"))));
        assert!(viewer.close());
        assert_eq!(viewer.shell_folder(), None);
    }

    #[test]
    fn open_in_app_copies_another_hosts_file_once_and_reports_only_while_it_shows() {
        let tab = NativeTabId::for_tests(1);
        let mut viewer = FileViewer::default();
        viewer.open(tab, session(), path("a.md"), TerminalPathKind::File);
        assert_eq!(viewer.begin_copy(), None, "a file here opens in place");

        let remote = HostSession::remote(
            notebook(),
            SessionName::try_new("atlas".to_owned()).unwrap(),
        );
        let shown = read(viewer.open(tab, remote, path("a.md"), TerminalPathKind::File));
        let copy = viewer.begin_copy().unwrap();
        assert_eq!((copy.host(), copy.path()), (&notebook(), shown.path()));
        assert_eq!(viewer.file_notice(), Some(&FileNotice::Copying(notebook())));
        assert!(viewer.copying());
        assert_eq!(viewer.begin_copy(), None, "one copy runs at a time");

        let partial = "the host sent only part of the file".to_owned();
        assert!(viewer.copy_finished(&copy, Some(partial.clone())));
        assert_eq!(viewer.file_notice(), Some(&FileNotice::Failed(partial)));
        let again = viewer.begin_copy().unwrap();
        assert!(viewer.copy_finished(&again, None));
        assert_eq!(viewer.file_notice(), None);

        let left = viewer.begin_copy().unwrap();
        viewer.select_file(path("b.md")).unwrap();
        assert!(!viewer.copy_finished(&left, None));
        assert!(!viewer.copying());
    }

    #[test]
    fn a_failure_reaches_only_the_file_that_still_shows() {
        let tab = NativeTabId::for_tests(1);
        let mut viewer = FileViewer::default();
        let first = read(viewer.open(tab, session(), path("a.md"), TerminalPathKind::File));
        viewer.file_failed(&first, "no application handles it".to_owned());
        assert_eq!(
            viewer.file_notice(),
            Some(&FileNotice::Failed("no application handles it".to_owned()))
        );

        let second = viewer.select_file(path("a.md")).unwrap();
        assert_eq!(viewer.file_notice(), None);
        viewer.file_failed(&first, "late".to_owned());
        assert_eq!(viewer.file_notice(), None);
        viewer.file_failed(&second, "now".to_owned());
        assert_eq!(
            viewer.file_notice(),
            Some(&FileNotice::Failed("now".to_owned()))
        );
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

    #[test]
    fn a_folder_opens_on_the_desktop_here_and_as_a_tree_from_another_host() {
        let file = TerminalPathKind::File;
        let folder = TerminalPathKind::Directory;
        assert_eq!(
            FolderOpening::for_path(&session(), path("a.md"), file),
            FolderOpening::RevealFile(path("a.md"))
        );
        assert_eq!(
            FolderOpening::for_path(&session(), path("docs"), folder),
            FolderOpening::OpenFolder(path("docs"))
        );
        let remote = HostSession::remote(
            notebook(),
            SessionName::try_new("atlas".to_owned()).unwrap(),
        );
        assert_eq!(
            FolderOpening::for_path(&remote, path("docs/a.md"), file),
            FolderOpening::Viewer {
                path: path("docs"),
                kind: folder
            }
        );
        assert_eq!(
            FolderOpening::for_path(&remote, path("docs"), folder),
            FolderOpening::Viewer {
                path: path("docs"),
                kind: folder
            }
        );
    }
}
