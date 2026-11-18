//! Path peeks: paths marked under the pointer while Ctrl is held in the terminal, and the file
//! viewer card with its folder tree over the stage, where Ctrl+click opens them, for a window that
//! offers them.

use std::rc::{Rc, Weak};

use mimux_gui::{
    path_hover::{MarkedPath, PathClick},
    session_files::SessionFiles,
    window_shell::{ScratchFolder, tabs::NativeTabId},
};
use mimux_models::{HostSession, ProjectPath, files::AbsoluteFilePath};

use super::{SessionWindow, keyboard_return_handler};
use crate::{
    content_area::ContentArea,
    file_viewer_card::{FileViewerCard, ShellOpened},
    terminal_path_hover::{PathOpened, TerminalPathHover},
    window_view::WindowView,
};

pub(super) struct PathPeeks {
    /// Marks paths under the pointer while Ctrl is held and opens them in `viewer`.
    hover: Rc<TerminalPathHover>,
    viewer: Rc<FileViewerCard>,
}

impl PathPeeks {
    /// Marks paths in `content`'s terminal and adds the file viewer over `stage`, above the
    /// overlays already there.
    pub(super) fn new(
        session: &Weak<SessionWindow>,
        stage: &gtk4::Overlay,
        content: &ContentArea,
        files: SessionFiles,
    ) -> Self {
        let viewer = FileViewerCard::new(
            files.clone(),
            Rc::new(keyboard_return_handler(session.clone())),
            shell_open_handler(session.clone()),
        );
        stage.add_overlay(viewer.widget());
        let hover = content.hover_paths(files, path_open_handler(session.clone()));
        Self { hover, viewer }
    }

    /// Has the file viewer and the path hover follow the shown tab.
    pub(super) fn show(&self, view: &WindowView) {
        self.viewer
            .follow_tab(view.shown_session.as_ref().map(|(tab, _)| *tab));
        self.hover.set_session(view.shown_session.clone());
    }

    /// Whether the file viewer shows, holding the keyboard.
    pub(super) fn viewer_open(&self) -> bool {
        self.viewer.is_open()
    }

    fn open(&self, tab: NativeTabId, session: HostSession, marked: MarkedPath, click: PathClick) {
        match click {
            PathClick::Open => self.viewer.open(tab, session, marked.path),
            PathClick::OpenFolder => self.viewer.open_folder(tab, session, marked.path),
        }
    }
}

impl SessionWindow {
    /// Opens a shell in `folder` on `session`'s machine, in a tab right after `session`'s in
    /// a window that keeps its own sessions, and otherwise in the quake window.
    fn open_shell_in_folder(&self, session: HostSession, folder: &AbsoluteFilePath) {
        let Ok(directory) = ProjectPath::try_new(folder.as_path().to_path_buf()) else {
            return;
        };
        self.shell.borrow().start_scratch(
            session.host().cloned(),
            Some(session),
            ScratchFolder::Chosen(directory),
        );
        self.refresh();
    }

    /// Whether the file viewer shows, holding the keyboard.
    pub(super) fn viewer_open(&self) -> bool {
        self.paths.as_ref().is_some_and(PathPeeks::viewer_open)
    }

    /// Opens a path clicked with Ctrl held in `tab`, which shows `session`, in the file viewer,
    /// or its folder; the quake's session list steps aside for it.
    fn open_path(
        &self,
        tab: NativeTabId,
        session: HostSession,
        marked: MarkedPath,
        click: PathClick,
    ) {
        let Some(paths) = &self.paths else {
            return;
        };
        self.close_quake_list();
        paths.open(tab, session, marked, click);
        self.refresh();
    }
}

fn shell_open_handler(session: Weak<SessionWindow>) -> ShellOpened {
    Rc::new(move |host_session, folder| {
        if let Some(session) = session.upgrade() {
            session.open_shell_in_folder(host_session, &folder);
        }
    })
}

fn path_open_handler(session: Weak<SessionWindow>) -> PathOpened {
    Rc::new(move |tab, host_session, marked, click| {
        if let Some(session) = session.upgrade() {
            session.open_path(tab, host_session, marked, click);
        }
    })
}
