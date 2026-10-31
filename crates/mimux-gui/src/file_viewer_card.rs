//! The main window's file viewer, after the MUX-0294 Centered card and Tree picks: a card over
//! the dimmed terminal showing a path Ctrl+clicked in a tab. A file opens in the read-only viewer
//! with its editor-style tab; a folder opens as a tree whose subfolders open beneath themselves
//! and whose files open in the same viewer, with back returning to the tree. Esc steps back, or
//! closes the card, as does a click outside it; [`FileViewer`] owns what shows.

mod viewer_header;

use std::{
    cell::RefCell,
    rc::{Rc, Weak},
};

use gtk4::{gdk, gio, glib, pango, prelude::*};
use mimux_gui::{
    file_viewer::{FileRead, FileViewer, FolderLoad, ViewerRequest},
    folder_tree::{FolderTree, TreeNote, TreeRow},
    session_files::{FolderEntry, ResolvedTerminalPath, SessionFiles},
    window_shell::tabs::NativeTabId,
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
};

const PAGE_FOLDER: &str = "folder";
const PAGE_FILE: &str = "file";
const CARD_WIDTH_MAX: i32 = 1180;
const CARD_HEIGHT_MAX: i32 = 820;
const CARD_MARGIN: i32 = 32;
const TREE_INDENT_PX: i32 = 20;
/// The width of a folder's open or closed arrow, which files leave blank to stay aligned.
const TREE_TWISTY_PX: i32 = 14;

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
    state: RefCell<FileViewer>,
    /// The rows the tree shows, in the list's order.
    rows: RefCell<Vec<TreeRow>>,
    reading: RefCell<Option<glib::JoinHandle<()>>>,
    listing: RefCell<Vec<glib::JoinHandle<()>>>,
    on_close: Rc<dyn Fn()>,
}

impl FileViewerCard {
    /// `on_close` runs once the card closes, so the window can give the keyboard back.
    pub(crate) fn new(files: SessionFiles, on_close: Rc<dyn Fn()>) -> Rc<Self> {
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
            let pages = gtk4::Stack::builder().vexpand(true).hexpand(true).build();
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
            layer.append(&clamp);
            let motion = Motion::rising_within(&layer, &clamp);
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
                state: RefCell::default(),
                rows: RefCell::default(),
                reading: RefCell::default(),
                listing: RefCell::default(),
                on_close,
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
        self.header.open.set_visible(local);
        self.tree_header.open.set_visible(local);
        self.preview.set_local(local);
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
        let open = |card: &Rc<Self>, button: &gtk4::Button| {
            if let Some(path) = card.shown_path() {
                file_actions::open_in_app(button, path.as_path());
            }
        };
        let copy = |card: &Rc<Self>, button: &gtk4::Button| {
            if let Some(path) = card.shown_path() {
                file_actions::copy_path(button, path.as_str());
            }
        };
        on_click(&self.header.open, self, open);
        on_click(&self.tree_header.open, self, open);
        on_click(&self.header.copy, self, copy);
        on_click(&self.tree_header.copy, self, copy);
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
            let modified = modifiers.intersects(
                gdk::ModifierType::CONTROL_MASK
                    | gdk::ModifierType::ALT_MASK
                    | gdk::ModifierType::SUPER_MASK,
            );
            if key != gdk::Key::Escape || modified {
                return glib::Propagation::Proceed;
            }
            if let Some(card) = card.upgrade() {
                card.back();
            }
            glib::Propagation::Stop
        });
        self.layer.add_controller(keys);
        let outside = gtk4::GestureClick::new();
        let card = Rc::downgrade(self);
        outside.connect_pressed(move |gesture, _, x, y| {
            let Some(card) = card.upgrade() else {
                return;
            };
            let inside = card
                .layer
                .pick(x, y, gtk4::PickFlags::DEFAULT)
                .is_some_and(|picked| picked == card.card || picked.is_ancestor(&card.card));
            if !inside {
                gesture.set_state(gtk4::EventSequenceState::Claimed);
                glib::idle_add_local_once(move || card.close());
            }
        });
        self.layer.add_controller(outside);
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
        let (session, folder) = {
            let state = self.state.borrow();
            let Some(session) = state.session().cloned() else {
                return;
            };
            (session, state.tree().map(|tree| file_name(tree.root())))
        };
        self.header.show_path(read.path());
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
            let listing = pending
                .await
                .map_err(|error| capitalized(&error.to_string()));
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

    /// Redraws the tree's rows, keeping the selected entry selected.
    fn show_rows(&self) {
        let rows = self
            .state
            .borrow()
            .tree()
            .map(FolderTree::rows)
            .unwrap_or_default();
        let selected = self
            .tree
            .selected_row()
            .and_then(|row| usize::try_from(row.index()).ok())
            .and_then(|index| self.rows.borrow().get(index).and_then(entry_path).cloned());
        let had_focus = self.tree.focus_child().is_some();
        while let Some(row) = self.tree.row_at_index(0) {
            self.tree.remove(&row);
        }
        let mut selected_index = None;
        for (index, row) in rows.iter().enumerate() {
            if selected.is_some() && entry_path(row) == selected.as_ref() {
                selected_index = Some(index);
            }
            self.tree.append(&tree_row(row));
        }
        let selected_row = selected_index
            .and_then(|index| i32::try_from(index).ok())
            .and_then(|index| self.tree.row_at_index(index));
        self.tree.select_row(selected_row.as_ref());
        if had_focus && let Some(row) = selected_row {
            row.grab_focus();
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
            MarkdownLink::Web(url) => open_web_link(&self.layer, url.as_str()),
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

fn open_web_link(widget: &gtk4::Box, uri: &str) {
    let window = widget.root().and_downcast::<gtk4::Window>();
    gtk4::UriLauncher::new(uri).launch(window.as_ref(), None::<&gio::Cancellable>, move |result| {
        if let Err(error) = result {
            eprintln!("opening a preview link: {error}");
        }
    });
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

fn capitalized(text: &str) -> String {
    let mut characters = text.chars();
    characters.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(characters).collect()
    })
}
