//! The file viewer, after the MUX-0294 Centered card and Tree picks: a card over the dimmed
//! terminal showing a path Ctrl+clicked in a tab, which slims its margin and headers in a narrow
//! window such as the quake. A file opens in the read-only viewer
//! with its editor-style tab; a folder opens as a tree whose subfolders open beneath themselves
//! and whose files open in the same viewer, with back returning to the tree. Esc steps back, or
//! closes the card, as does a click outside it; [`FileViewer`] owns what shows. Open in app
//! opens a file on this machine in place, and another host's file from a copy it brings here;
//! Open folder shows a file of this machine in the desktop's file manager; Open shell here
//! starts a shell in the shown folder, or the shown file's, on the session's machine.

mod viewer_header;

use std::{
    cell::RefCell,
    rc::{Rc, Weak},
};

use gtk4::{gdk, glib, pango, prelude::*};
use libadwaita::prelude::BreakpointBinExt as _;
use mimux_gui::{
    desktop_clock::desktop_clock,
    file_viewer::{FileRead, FileViewer, FolderLoad, FolderOpening, ViewerRequest},
    folder_tree::{FolderTree, TreeNote, TreeRow, row_splice},
    key_classes::holds_chord_modifier,
    remote_file_copies::RemoteFileCopies,
    session_files::{FolderEntry, ListFolderError, ResolvedTerminalPath, SessionFiles},
    window_shell::{
        status_card::{HostRefusedWork, host_refusal_message},
        tabs::NativeTabId,
    },
};
use mimux_models::{
    HostSession, file_preview::markdown::MarkdownLink, files::AbsoluteFilePath,
    terminal::TerminalPathKind,
};

use self::viewer_header::{TreeHeader, ViewerHeader, file_icon, file_name};
use crate::{
    file_actions,
    file_preview_view::{FilePreviewView, MarkdownMode},
    motion::Motion,
    sentence::capitalized,
    stage_card::{self, OutsidePress},
};

const PAGE_FOLDER: &str = "folder";
const PAGE_FILE: &str = "file";
const CARD_WIDTH_MAX: i32 = 1180;
const CARD_HEIGHT_MAX: i32 = 820;
const CARD_MARGIN: i32 = 32;
/// Below this width, as in a narrow quake, the card keeps a slimmer margin and its headers drop
/// their hints, so it fits down to the quake's narrowest terminal.
const NARROW_CONDITION: &str = "max-width: 440sp";
const NARROW_CARD_MARGIN: i32 = 8;
/// The smallest stage the card lays itself out for.
const CARD_SIZE_MIN_PX: (i32, i32) = (160, 160);
const TREE_INDENT_PX: i32 = 20;
/// The width of a folder's open or closed arrow, which files leave blank to stay aligned.
const TREE_TWISTY_PX: i32 = 14;

/// Slims the card's margin and its headers below [`NARROW_CONDITION`].
fn narrow_with(
    bin: &libadwaita::BreakpointBin,
    clamp: &libadwaita::Clamp,
    header: &ViewerHeader,
    tree_header: &TreeHeader,
) {
    let condition = match libadwaita::BreakpointCondition::parse(NARROW_CONDITION) {
        Ok(condition) => condition,
        Err(error) => {
            eprintln!("the file viewer keeps its wide layout at every width: {error}");
            return;
        }
    };
    let narrow = libadwaita::Breakpoint::new(condition);
    for margin in ["margin-start", "margin-end", "margin-top", "margin-bottom"] {
        narrow.add_setter(clamp, margin, Some(&NARROW_CARD_MARGIN.to_value()));
    }
    header.narrow_with(&narrow);
    tree_header.narrow_with(&narrow);
    bin.add_breakpoint(narrow);
}

pub(crate) struct FileViewerCard {
    layer: gtk4::Box,
    motion: Motion,
    card: gtk4::Box,
    pages: gtk4::Stack,
    tree_header: TreeHeader,
    tree: gtk4::ListBox,
    header: ViewerHeader,
    preview: Rc<FilePreviewView>,
    files: SessionFiles,
    /// Where another host's files are copied for Open in app; `None` without a cache directory.
    copies: Option<RemoteFileCopies>,
    state: RefCell<FileViewer>,
    /// The rows the tree shows, in the list's order.
    rows: RefCell<Vec<TreeRow>>,
    reading: RefCell<Option<glib::JoinHandle<()>>>,
    listing: RefCell<Vec<glib::JoinHandle<()>>>,
    /// Brings the shown file from its host for Open in app.
    copying: RefCell<Option<glib::JoinHandle<()>>>,
    on_close: Rc<dyn Fn()>,
    on_shell: ShellOpened,
}

/// Opens a shell in a folder on the machine of the session whose card showed it.
pub(crate) type ShellOpened = Rc<dyn Fn(HostSession, AbsoluteFilePath)>;

impl FileViewerCard {
    /// `on_close` runs once the card closes, so the window can give the keyboard back, and
    /// `on_shell` once Open shell here closed it.
    pub(crate) fn new(
        files: SessionFiles,
        on_close: Rc<dyn Fn()>,
        on_shell: ShellOpened,
    ) -> Rc<Self> {
        Rc::new_cyclic(|weak: &Weak<Self>| {
            let tree_header = TreeHeader::new();
            let tree = gtk4::ListBox::builder()
                .selection_mode(gtk4::SelectionMode::Browse)
                .activate_on_single_click(true)
                .css_classes(["file-viewer-tree"])
                .build();
            let tree_scroller = gtk4::ScrolledWindow::builder()
                .hscrollbar_policy(gtk4::PolicyType::Never)
                .vexpand(true)
                .child(&tree)
                .build();
            let folder_page = gtk4::Box::builder()
                .orientation(gtk4::Orientation::Vertical)
                .build();
            folder_page.append(tree_header.widget());
            folder_page.append(&tree_scroller);
            let preview = linked_preview(weak.clone());
            let header = ViewerHeader::new();
            let file_page = gtk4::Box::builder()
                .orientation(gtk4::Orientation::Vertical)
                .build();
            file_page.append(header.widget());
            file_page.append(preview.widget());
            // Only the shown page sets the width, so a narrow card fits the one it shows.
            let pages = gtk4::Stack::builder()
                .vexpand(true)
                .hexpand(true)
                .hhomogeneous(false)
                .build();
            pages.add_named(&folder_page, Some(PAGE_FOLDER));
            pages.add_named(&file_page, Some(PAGE_FILE));
            let card = gtk4::Box::builder()
                .orientation(gtk4::Orientation::Vertical)
                .vexpand(true)
                .focusable(true)
                .overflow(gtk4::Overflow::Hidden)
                .css_classes(["file-viewer-card"])
                .build();
            card.append(&pages);
            let width = libadwaita::Clamp::builder()
                .maximum_size(CARD_WIDTH_MAX)
                .tightening_threshold(CARD_WIDTH_MAX)
                .child(&card)
                .build();
            let clamp = libadwaita::Clamp::builder()
                .orientation(gtk4::Orientation::Vertical)
                .maximum_size(CARD_HEIGHT_MAX)
                .tightening_threshold(CARD_HEIGHT_MAX)
                .child(&width)
                .hexpand(true)
                .vexpand(true)
                .margin_top(CARD_MARGIN)
                .margin_bottom(CARD_MARGIN)
                .margin_start(CARD_MARGIN)
                .margin_end(CARD_MARGIN)
                .build();
            let layer = gtk4::Box::builder()
                .hexpand(true)
                .vexpand(true)
                .css_classes(["file-viewer-layer"])
                .build();
            let (width, height) = CARD_SIZE_MIN_PX;
            let bin = libadwaita::BreakpointBin::builder()
                .width_request(width)
                .height_request(height)
                .hexpand(true)
                .vexpand(true)
                .child(&clamp)
                .build();
            narrow_with(&bin, &clamp, &header, &tree_header);
            let motion = Motion::rising_within(&layer, &bin);
            layer.append(motion.widget());
            Self {
                layer,
                motion,
                card,
                pages,
                tree_header,
                tree,
                header,
                preview,
                files,
                copies: RemoteFileCopies::in_user_cache(),
                state: RefCell::default(),
                rows: RefCell::default(),
                reading: RefCell::default(),
                listing: RefCell::default(),
                copying: RefCell::default(),
                on_close,
                on_shell,
            }
        })
        .connect()
    }

    pub(crate) const fn widget(&self) -> &gtk4::Box {
        &self.layer
    }

    pub(crate) fn is_open(&self) -> bool {
        self.state.borrow().session().is_some()
    }

    /// Shows `path`, which `tab`'s terminal showed for `session`, replacing what showed.
    pub(crate) fn open(
        self: &Rc<Self>,
        tab: NativeTabId,
        session: HostSession,
        path: ResolvedTerminalPath,
    ) {
        self.stop_tasks();
        let local = session.host().is_none();
        let session_name = session.name().to_string();
        let request = self
            .state
            .borrow_mut()
            .open(tab, session, path.path, path.kind);
        self.tree_header.open.set_visible(local);
        self.header.folder.set_visible(local);
        self.tree_header.escape.show(&session_name);
        self.motion.open();
        match request {
            ViewerRequest::Read(read) => self.read(read),
            ViewerRequest::List(load) => {
                self.tree_header.show_folder(load.folder());
                self.show_tree();
                self.list(load);
            }
        }
    }

    /// Opens the folder holding `path`, or the folder it names, which `tab`'s terminal showed for
    /// `session`: on this machine in the desktop's file manager, leaving the card as it is, and
    /// from another host as a tree in the card.
    pub(crate) fn open_folder(
        self: &Rc<Self>,
        tab: NativeTabId,
        session: HostSession,
        path: ResolvedTerminalPath,
    ) {
        let report = |error: glib::Error| {
            tracing::warn!(%error, "opening a terminal path's folder failed");
        };
        match FolderOpening::for_path(&session, path.path, path.kind) {
            FolderOpening::RevealFile(file) => {
                file_actions::open_containing_folder(&self.layer, file.as_path(), report);
            }
            FolderOpening::OpenFolder(folder) => {
                file_actions::open_in_app(&self.layer, folder.as_path(), report);
            }
            FolderOpening::Viewer { path: shown, kind } => self.open(
                tab,
                session,
                ResolvedTerminalPath {
                    path: shown,
                    kind,
                    columns: path.columns,
                },
            ),
        }
    }

    /// Closes the card unless `shown` is the tab it opened from.
    pub(crate) fn follow_tab(&self, shown: Option<NativeTabId>) {
        if self.state.borrow_mut().follow_tab(shown) {
            self.hide();
        }
    }

    pub(crate) fn close(&self) {
        if self.state.borrow_mut().close() {
            self.hide();
            (self.on_close)();
        }
    }

    fn connect(self: Rc<Self>) -> Rc<Self> {
        let card = Rc::downgrade(&self);
        self.tree.connect_row_activated(move |_, row| {
            if let Some(card) = card.upgrade() {
                card.activate_row(row.index());
            }
        });
        on_click(&self.header.back, &self, |card, _| card.back());
        on_click(&self.header.close, &self, |card, _| card.close());
        on_click(&self.tree_header.close, &self, |card, _| card.close());
        self.connect_mode_button(&self.header.rendered, MarkdownMode::Rendered);
        self.connect_mode_button(&self.header.source, MarkdownMode::Source);
        self.connect_path_actions();
        self.connect_dismissal();
        self
    }

    /// Open in app and Copy path act on the shown file, or on the tree's folder.
    fn connect_path_actions(self: &Rc<Self>) {
        let open = |card: &Rc<Self>, button: &gtk4::Button| card.open_in_app(button);
        let copy = |card: &Rc<Self>, button: &gtk4::Button| {
            if let Some(path) = card.shown_path() {
                file_actions::copy_path(button, path.as_str());
            }
        };
        on_click(&self.header.open, self, open);
        on_click(&self.tree_header.open, self, open);
        if let Some(button) = self.preview.open_in_app_button() {
            on_click(&button, self, open);
        }
        on_click(&self.header.copy, self, copy);
        on_click(&self.header.folder, self, |card, button| {
            card.open_containing_folder(button);
        });
        on_click(&self.tree_header.copy, self, copy);
        on_click(&self.header.shell, self, |card, _| card.open_shell());
        on_click(&self.tree_header.shell, self, |card, _| card.open_shell());
    }

    /// Closes the card and opens a shell in the shown file's folder, or the tree's, on its
    /// session's machine.
    fn open_shell(&self) {
        let Some((session, folder)) = self.state.borrow().shell_folder() else {
            return;
        };
        self.close();
        (self.on_shell)(session, folder);
    }

    /// Opens the shown file or folder on this machine in its default application; another host's
    /// file opens from a copy brought here, and its folders offer no Open in app.
    fn open_in_app(self: &Rc<Self>, button: &gtk4::Button) {
        let (local, read, root) = {
            let state = self.state.borrow();
            let Some(session) = state.session() else {
                return;
            };
            (
                session.host().is_none(),
                state.shown_read().cloned(),
                state.tree().map(|tree| tree.root().clone()),
            )
        };
        match (local, read, root) {
            (true, Some(read), _) => {
                let path = read.path().clone();
                let on_failure = self.file_failure_handler(read, file_name(&path));
                file_actions::open_in_app(button, path.as_path(), on_failure);
            }
            (true, None, Some(root)) => {
                let on_failure = self.tree_failure_handler(root.clone());
                file_actions::open_in_app(button, root.as_path(), on_failure);
            }
            (false, Some(read), _) => self.open_copy(read),
            (_, None, _) => {}
        }
    }

    /// Opens the desktop's file manager on the shown file's folder with the file selected; another
    /// host's files offer no Open folder.
    fn open_containing_folder(self: &Rc<Self>, button: &gtk4::Button) {
        let read = {
            let state = self.state.borrow();
            if state
                .session()
                .is_none_or(|session| session.host().is_some())
            {
                return;
            }
            state.shown_read().cloned()
        };
        let Some(read) = read else {
            return;
        };
        let path = read.path().clone();
        let subject = format!("the folder of {}", file_name(&path));
        let on_failure = self.file_failure_handler(read, subject);
        file_actions::open_containing_folder(button, path.as_path(), on_failure);
    }

    /// Copies `read`'s file from its host and opens the copy, which the header says meanwhile;
    /// one copy runs at a time, and leaving the file or closing the card cancels it.
    fn open_copy(self: &Rc<Self>, read: FileRead) {
        let Some(copies) = self.copies.clone() else {
            self.state.borrow_mut().file_failed(
                &read,
                "This machine has no cache folder to copy the file into".to_owned(),
            );
            self.show_file_notice();
            return;
        };
        let Some(copy) = self.state.borrow_mut().begin_copy() else {
            return;
        };
        self.show_file_notice();
        let size_bytes = self.preview.shown_size_bytes(copy.path());
        let on_launch_failure = self.file_failure_handler(read, file_name(copy.path()));
        let pending =
            self.files
                .copy_from_host(copy.host().clone(), copy.path().clone(), size_bytes, copies);
        let card = Rc::downgrade(self);
        let task = glib::spawn_future_local(async move {
            let result = pending.await;
            let Some(card) = card.upgrade() else {
                return;
            };
            card.copying.take();
            let failure = result
                .as_ref()
                .err()
                .map(|error| format!("Copying from {} failed: {error}", copy.host().as_ref()));
            let current = card.state.borrow_mut().copy_finished(&copy, failure);
            card.show_file_notice();
            if current && let Ok(path) = result {
                file_actions::open_in_app(&card.header.open, &path, on_launch_failure);
            }
        });
        self.copying.replace(Some(task));
    }

    /// Shows what the shown file's header says, offering Open in app unless a copy runs.
    fn show_file_notice(&self) {
        let state = self.state.borrow();
        self.header.show_notice(state.file_notice());
        let open_sensitive = !state.copying();
        self.header.open.set_sensitive(open_sensitive);
        if let Some(button) = self.preview.open_in_app_button() {
            button.set_sensitive(open_sensitive);
        }
    }

    /// Says in the header of `read`'s file, while it still shows, why `subject` did not open.
    fn file_failure_handler(
        self: &Rc<Self>,
        read: FileRead,
        subject: String,
    ) -> impl FnOnce(glib::Error) + 'static {
        let card = Rc::downgrade(self);
        move |error| {
            if let Some(card) = card.upgrade() {
                let message = format!("Couldn’t open {subject}: {error}");
                card.state.borrow_mut().file_failed(&read, message);
                card.show_file_notice();
            }
        }
    }

    /// Says in the tree's header, while the tree of `root` shows, why the folder did not open.
    fn tree_failure_handler(
        self: &Rc<Self>,
        root: AbsoluteFilePath,
    ) -> impl FnOnce(glib::Error) + 'static {
        let card = Rc::downgrade(self);
        move |error| {
            let Some(card) = card.upgrade() else {
                return;
            };
            let state = card.state.borrow();
            if state.file().is_none() && state.tree().is_some_and(|tree| tree.root() == &root) {
                card.tree_header
                    .show_failure(&format!("Couldn’t open {}: {error}", file_name(&root)));
            }
        }
    }

    fn shown_path(&self) -> Option<AbsoluteFilePath> {
        let state = self.state.borrow();
        state
            .file()
            .or_else(|| state.tree().map(FolderTree::root))
            .cloned()
    }

    /// Esc steps back from a file to its tree, or closes the card, as a press outside it does.
    fn connect_dismissal(self: &Rc<Self>) {
        let keys = gtk4::EventControllerKey::new();
        let card = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, modifiers| {
            if key != gdk::Key::Escape || holds_chord_modifier(modifiers) {
                return glib::Propagation::Proceed;
            }
            if let Some(card) = card.upgrade() {
                card.back();
            }
            glib::Propagation::Stop
        });
        self.layer.add_controller(keys);
        let card = Rc::downgrade(self);
        stage_card::on_press_outside(&self.layer, &self.card, OutsidePress::Taken, move || {
            close_when_idle(card.clone());
        });
    }

    fn connect_mode_button(self: &Rc<Self>, button: &gtk4::ToggleButton, mode: MarkdownMode) {
        let card = Rc::downgrade(self);
        button.connect_clicked(move |_| {
            if let Some(card) = card.upgrade() {
                card.preview.set_markdown_mode(mode);
                card.header.show_mode(card.preview.markdown_mode());
            }
        });
    }

    fn read(self: &Rc<Self>, read: FileRead) {
        abort_task(&self.reading);
        abort_task(&self.copying);
        let (session, folder) = {
            let state = self.state.borrow();
            let Some(session) = state.session().cloned() else {
                return;
            };
            (session, state.tree().map(|tree| file_name(tree.root())))
        };
        self.header.show_path(read.path());
        self.show_file_notice();
        self.header.back.set_visible(folder.is_some());
        let destination = folder.unwrap_or_else(|| session.name().to_string());
        self.header
            .back
            .set_tooltip_text(Some(&format!("Back to {destination}")));
        self.header.escape.show(&destination);
        self.preview.show_loading();
        self.pages.set_visible_child_name(PAGE_FILE);
        self.card.grab_focus();
        let pending = self.files.read_file(&session, read.path().clone());
        let card = Rc::downgrade(self);
        self.reading
            .replace(Some(glib::spawn_future_local(async move {
                let result = pending.await;
                let Some(card) = card.upgrade() else {
                    return;
                };
                if !card.state.borrow().is_current(&read) {
                    return;
                }
                match result {
                    Ok(preview) => {
                        card.header.show_metadata(&preview);
                        card.preview.show(preview);
                        card.header.show_mode(card.preview.markdown_mode());
                    }
                    Err(error) => card.preview.show_failure(&error),
                }
            })));
    }

    fn list(self: &Rc<Self>, load: FolderLoad) {
        let Some(session) = self.state.borrow().session().cloned() else {
            return;
        };
        let pending = self.files.list_folder(&session, load.folder().clone());
        let card = Rc::downgrade(self);
        let task = glib::spawn_future_local(async move {
            let listing = pending.await.map_err(|error| match &error {
                ListFolderError::HostUnavailable(unavailable) => host_refusal_message(
                    unavailable,
                    HostRefusedWork::FolderLoad,
                    &jiff::Zoned::now(),
                    desktop_clock(),
                ),
                _ => capitalized(&error.to_string()),
            });
            let Some(card) = card.upgrade() else {
                return;
            };
            if card.state.borrow_mut().folder_listed(&load, listing) {
                card.show_rows();
            }
        });
        self.listing.borrow_mut().push(task);
    }

    fn show_tree(&self) {
        abort_task(&self.reading);
        abort_task(&self.copying);
        self.preview.show_loading();
        self.show_rows();
        self.pages.set_visible_child_name(PAGE_FOLDER);
        match self.tree.selected_row() {
            Some(row) => {
                row.grab_focus();
            }
            None => {
                self.card.grab_focus();
            }
        }
    }

    /// Redraws the tree's rows that changed, since rebuilding 2000 rows stalled the window over
    /// a second, keeping the selected entry selected.
    fn show_rows(&self) {
        let rows = self.state.borrow().tree().map_or_default(FolderTree::rows);
        let selected = self
            .tree
            .selected_row()
            .and_then(|row| usize::try_from(row.index()).ok())
            .and_then(|index| self.rows.borrow().get(index).and_then(entry_path).cloned());
        let had_focus = self.tree.focus_child().is_some();
        let splice = row_splice(&self.rows.borrow(), &rows);
        let Ok(start) = i32::try_from(splice.start) else {
            return;
        };
        for _ in 0..splice.removed {
            if let Some(row) = self.tree.row_at_index(start) {
                self.tree.remove(&row);
            }
        }
        for (position, row) in (start..).zip(&rows[splice.inserted]) {
            self.tree.insert(&tree_row(row), position);
        }
        if self.tree.selected_row().is_none()
            && let Some(selected) = selected
            && let Some(index) = rows
                .iter()
                .position(|row| entry_path(row) == Some(&selected))
            && let Some(row) = i32::try_from(index)
                .ok()
                .and_then(|index| self.tree.row_at_index(index))
        {
            self.tree.select_row(Some(&row));
            if had_focus {
                row.grab_focus();
            }
        }
        self.rows.replace(rows);
    }

    fn activate_row(self: &Rc<Self>, index: i32) {
        let Some(row) = usize::try_from(index)
            .ok()
            .and_then(|index| self.rows.borrow().get(index).cloned())
        else {
            return;
        };
        let TreeRow::Entry { path, entry, .. } = row else {
            return;
        };
        match entry.kind {
            TerminalPathKind::Directory => {
                let load = self.state.borrow_mut().toggle_folder(&path);
                self.show_rows();
                if let Some(load) = load {
                    self.list(load);
                }
            }
            TerminalPathKind::File => self.open_file(path),
        }
    }

    fn open_file(self: &Rc<Self>, path: AbsoluteFilePath) {
        let read = self.state.borrow_mut().select_file(path);
        if let Some(read) = read {
            self.read(read);
        }
    }

    /// Returns from a file to its tree, or closes the card when it shows no tree.
    fn back(&self) {
        if self.state.borrow_mut().back() {
            self.show_tree();
        } else {
            self.close();
        }
    }

    fn follow_link(self: &Rc<Self>, link: MarkdownLink) {
        match link {
            MarkdownLink::File(path) => {
                if let Ok(path) = AbsoluteFilePath::try_new(path) {
                    self.open_file(path);
                }
            }
            MarkdownLink::Web(url) => {
                let Some(document) = self.state.borrow().shown_read().cloned() else {
                    return;
                };
                let on_failure = self.file_failure_handler(document, url.as_str().to_owned());
                file_actions::open_web_link(&self.layer, url.as_str(), on_failure);
            }
            MarkdownLink::Anchor(_) => {}
        }
    }

    fn hide(&self) {
        self.stop_tasks();
        self.motion.close();
        self.preview.show_loading();
        self.rows.replace(Vec::new());
        while let Some(row) = self.tree.row_at_index(0) {
            self.tree.remove(&row);
        }
    }

    fn stop_tasks(&self) {
        abort_task(&self.reading);
        abort_task(&self.copying);
        for task in self.listing.take() {
            task.abort();
        }
    }
}

impl Drop for FileViewerCard {
    fn drop(&mut self) {
        self.stop_tasks();
    }
}

/// Closes the card once the press that asked for it is handled, since closing hides the layer
/// that press reached.
fn close_when_idle(card: Weak<FileViewerCard>) {
    glib::idle_add_local_once(move || {
        if let Some(card) = card.upgrade() {
            card.close();
        }
    });
}

/// Runs `act` when `button` is clicked while the card lives.
fn on_click(
    button: &gtk4::Button,
    card: &Rc<FileViewerCard>,
    act: impl Fn(&Rc<FileViewerCard>, &gtk4::Button) + 'static,
) {
    let card = Rc::downgrade(card);
    button.connect_clicked(move |button| {
        if let Some(card) = card.upgrade() {
            act(&card, button);
        }
    });
}

fn linked_preview(card: Weak<FileViewerCard>) -> Rc<FilePreviewView> {
    FilePreviewView::new(Rc::new(move |link| {
        if let Some(card) = card.upgrade() {
            card.follow_link(link);
        }
    }))
}

fn abort_task(task: &RefCell<Option<glib::JoinHandle<()>>>) {
    if let Some(task) = task.borrow_mut().take() {
        task.abort();
    }
}

fn entry_path(row: &TreeRow) -> Option<&AbsoluteFilePath> {
    match row {
        TreeRow::Entry { path, .. } => Some(path),
        TreeRow::Note { .. } => None,
    }
}

fn tree_row(row: &TreeRow) -> gtk4::ListBoxRow {
    let (depth, content, activatable) = match row {
        TreeRow::Entry {
            depth,
            path,
            entry,
            expanded,
        } => (*depth, entry_content(path, entry, *expanded), true),
        TreeRow::Note { depth, note } => (*depth, note_content(note), false),
    };
    content.set_margin_start(i32::from(depth).saturating_mul(TREE_INDENT_PX));
    gtk4::ListBoxRow::builder()
        .child(&content)
        .activatable(activatable)
        .selectable(activatable)
        .build()
}

fn entry_content(path: &AbsoluteFilePath, entry: &FolderEntry, expanded: bool) -> gtk4::Box {
    let folder = entry.kind == TerminalPathKind::Directory;
    let twisty = gtk4::Image::builder()
        .width_request(TREE_TWISTY_PX)
        .css_classes(["file-viewer-twisty"])
        .build();
    if folder {
        twisty.set_icon_name(Some(if expanded {
            "pan-down-symbolic"
        } else {
            "pan-end-symbolic"
        }));
    }
    let icon = gtk4::Image::from_icon_name(if folder {
        "folder-symbolic"
    } else {
        file_icon(path.as_path())
    });
    icon.add_css_class("file-viewer-tree-icon");
    let name = gtk4::Label::builder()
        .label(&entry.name)
        .xalign(0.0)
        .hexpand(true)
        .ellipsize(pango::EllipsizeMode::Middle)
        .css_classes(["file-viewer-tree-name"])
        .build();
    let content = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(8)
        .tooltip_text(path.as_str())
        .css_classes(["file-viewer-tree-entry"])
        .build();
    if folder {
        content.add_css_class("folder");
    }
    content.append(&twisty);
    content.append(&icon);
    content.append(&name);
    if let (false, Some(size)) = (folder, entry.size_bytes) {
        content.append(
            &gtk4::Label::builder()
                .label(glib::format_size(size).as_str())
                .css_classes(["file-viewer-tree-size"])
                .build(),
        );
    }
    content
}

fn note_content(note: &TreeNote) -> gtk4::Box {
    let text = match note {
        TreeNote::Listing => "Loading…".to_owned(),
        TreeNote::Empty => "No subfolders or files quick-read shows".to_owned(),
        TreeNote::Failed(message) => message.clone(),
        TreeNote::Truncated => "More entries are not shown".to_owned(),
    };
    let label = gtk4::Label::builder()
        .label(&text)
        .xalign(0.0)
        .wrap(true)
        .margin_start(TREE_TWISTY_PX + 8)
        .build();
    let content = gtk4::Box::builder()
        .css_classes(["file-viewer-tree-note"])
        .build();
    content.append(&label);
    content
}
