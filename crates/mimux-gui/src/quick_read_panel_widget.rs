//! Recent files and the read-only viewer in the session window's shared panel slot. The window
//! binds only its shown local session; the watch receiver follows that tab even while hidden.

mod viewer_header;

use std::{
    cell::RefCell,
    rc::{Rc, Weak},
};

use gtk4::{gdk, gio, glib, pango, prelude::*};
use mimux_gui::{
    file_preview::FilePreviewReader, quick_read_panel::QuickReadPanelState,
    window_shell::tabs::NativeTabId,
};
use mimux_models::{RecentFiles, file_preview::markdown::MarkdownLink, files::AbsoluteFilePath};
use tokio::sync::watch;

use self::viewer_header::{ViewerHeader, file_icon, icon_button};
use crate::{
    file_actions,
    file_preview_view::{FilePreviewView, MarkdownMode},
};

const PAGE_LIST: &str = "list";
const PAGE_FILE: &str = "file";
const PANEL_WIDTH_MIN_PX: i32 = 280;

/// A local session whose recent files the header and panel follow.
pub(crate) struct QuickReadSession {
    tab: NativeTabId,
    name: String,
    recent_files: watch::Receiver<RecentFiles>,
}

impl QuickReadSession {
    pub(crate) const fn new(
        tab: NativeTabId,
        name: String,
        recent_files: watch::Receiver<RecentFiles>,
    ) -> Self {
        Self {
            tab,
            name,
            recent_files,
        }
    }
}

pub(crate) struct QuickReadPanel {
    root: gtk4::Box,
    pages: gtk4::Stack,
    subtitle: gtk4::Label,
    list: gtk4::ListBox,
    empty: gtk4::Label,
    header: ViewerHeader,
    preview: Rc<FilePreviewView>,
    reader: FilePreviewReader,
    state: RefCell<QuickReadPanelState>,
    session_name: RefCell<Option<String>>,
    files: RefCell<RecentFiles>,
    following: RefCell<Option<glib::JoinHandle<()>>>,
    reading: RefCell<Option<glib::JoinHandle<()>>>,
    on_close: Rc<dyn Fn()>,
    on_count: Rc<dyn Fn(Option<usize>)>,
}

impl QuickReadPanel {
    /// `on_count` runs with the shown local session's count, or `None` without an eligible tab.
    pub(crate) fn new(
        reader: FilePreviewReader,
        on_close: Rc<dyn Fn()>,
        on_count: Rc<dyn Fn(Option<usize>)>,
    ) -> Rc<Self> {
        Rc::new_cyclic(|weak: &Weak<Self>| {
            let subtitle = gtk4::Label::builder()
                .ellipsize(pango::EllipsizeMode::End)
                .css_classes(["quick-read-subtitle"])
                .build();
            let title = gtk4::Label::builder()
                .label("Recent files")
                .css_classes(["quick-read-title"])
                .build();
            let close = icon_button("window-close-symbolic", "Close recent files");
            close.set_halign(gtk4::Align::End);
            close.set_hexpand(true);
            let handler = on_close.clone();
            close.connect_clicked(move |_| handler());
            let heading = gtk4::Box::builder()
                .orientation(gtk4::Orientation::Horizontal)
                .spacing(10)
                .css_classes(["quick-read-heading"])
                .build();
            heading.append(&title);
            heading.append(&subtitle);
            heading.append(&close);
            let list = gtk4::ListBox::builder()
                .selection_mode(gtk4::SelectionMode::Browse)
                .activate_on_single_click(true)
                .css_classes(["quick-read-files"])
                .build();
            let empty = gtk4::Label::builder()
                .label("Recent files are available for sessions on this machine.")
                .wrap(true)
                .justify(gtk4::Justification::Center)
                .valign(gtk4::Align::Center)
                .vexpand(true)
                .css_classes(["quick-read-empty"])
                .build();
            list.set_placeholder(Some(&empty));
            let scroller = gtk4::ScrolledWindow::builder()
                .hscrollbar_policy(gtk4::PolicyType::Never)
                .vexpand(true)
                .child(&list)
                .build();
            let list_page = gtk4::Box::builder()
                .orientation(gtk4::Orientation::Vertical)
                .build();
            list_page.append(&heading);
            list_page.append(&scroller);
            let preview = linked_preview(weak.clone());
            let header = ViewerHeader::new();
            let file_page = gtk4::Box::builder()
                .orientation(gtk4::Orientation::Vertical)
                .build();
            file_page.append(header.widget());
            file_page.append(preview.widget());
            let pages = gtk4::Stack::builder().vexpand(true).hexpand(true).build();
            pages.add_named(&list_page, Some(PAGE_LIST));
            pages.add_named(&file_page, Some(PAGE_FILE));
            let root = gtk4::Box::builder()
                .orientation(gtk4::Orientation::Vertical)
                .width_request(PANEL_WIDTH_MIN_PX)
                .focusable(true)
                .css_classes(["quick-read-panel"])
                .build();
            root.append(&pages);
            Self {
                root,
                pages,
                subtitle,
                list,
                empty,
                header,
                preview,
                reader,
                state: RefCell::default(),
                session_name: RefCell::default(),
                files: RefCell::default(),
                following: RefCell::default(),
                reading: RefCell::default(),
                on_close,
                on_count,
            }
        })
        .connect_actions()
    }

    pub(crate) const fn widget(&self) -> &gtk4::Box {
        &self.root
    }

    pub(crate) fn opened(&self) {
        self.state.borrow_mut().open();
        self.show_list();
        self.focus_list();
    }

    pub(crate) fn closed(&self) {
        self.state.borrow_mut().close();
        self.show_list();
    }

    /// Rebinds the shown tab. A repeated binding keeps its selected file and current watcher.
    pub(crate) fn set_session(self: &Rc<Self>, session: Option<QuickReadSession>) {
        let tab = session.as_ref().map(|session| session.tab);
        if !self.state.borrow_mut().set_tab(tab) {
            return;
        }
        abort_task(&self.following);
        self.show_list();
        let Some(mut session) = session else {
            self.session_name.replace(None);
            self.replace_files(RecentFiles::default());
            return;
        };
        self.session_name.replace(Some(session.name));
        self.replace_files(session.recent_files.borrow_and_update().clone());
        let panel = Rc::downgrade(self);
        self.following
            .replace(Some(glib::spawn_future_local(follow_recent_files(
                panel,
                session.tab,
                session.recent_files,
            ))));
    }

    fn connect_actions(self: Rc<Self>) -> Rc<Self> {
        let panel = Rc::downgrade(&self);
        self.list.connect_row_activated(move |_, row| {
            let Some(panel) = panel.upgrade() else {
                return;
            };
            let Ok(index) = usize::try_from(row.index()) else {
                return;
            };
            let path = panel
                .files
                .borrow()
                .iter()
                .nth(index)
                .and_then(|file| file.as_path().to_str())
                .and_then(|path| AbsoluteFilePath::try_new(path.to_owned()).ok());
            if let Some(path) = path {
                panel.open_file(path);
            }
        });
        let panel = Rc::downgrade(&self);
        self.header.back.connect_clicked(move |_| {
            if let Some(panel) = panel.upgrade() {
                panel.back();
            }
        });
        let handler = self.on_close.clone();
        self.header.close.connect_clicked(move |_| handler());
        self.connect_mode_button(&self.header.rendered, MarkdownMode::Rendered);
        self.connect_mode_button(&self.header.source, MarkdownMode::Source);
        let panel = Rc::downgrade(&self);
        self.header.open.connect_clicked(move |button| {
            if let Some(panel) = panel.upgrade()
                && let Some(path) = panel.state.borrow().selected()
            {
                file_actions::open_in_app(button, path.as_path());
            }
        });
        let panel = Rc::downgrade(&self);
        self.header.copy.connect_clicked(move |button| {
            if let Some(panel) = panel.upgrade()
                && let Some(path) = panel.state.borrow().selected()
            {
                file_actions::copy_path(button, path.as_str());
            }
        });
        let keys = gtk4::EventControllerKey::new();
        let panel = Rc::downgrade(&self);
        keys.connect_key_pressed(move |_, key, _, modifiers| {
            let modified = modifiers.intersects(
                gdk::ModifierType::CONTROL_MASK
                    | gdk::ModifierType::ALT_MASK
                    | gdk::ModifierType::SUPER_MASK,
            );
            if key != gdk::Key::Escape || modified {
                return glib::Propagation::Proceed;
            }
            let Some(panel) = panel.upgrade() else {
                return glib::Propagation::Proceed;
            };
            if panel.state.borrow().selected().is_some() {
                panel.back();
            } else {
                (panel.on_close)();
            }
            glib::Propagation::Stop
        });
        self.root.add_controller(keys);
        self
    }

    fn connect_mode_button(self: &Rc<Self>, button: &gtk4::ToggleButton, mode: MarkdownMode) {
        let panel = Rc::downgrade(self);
        button.connect_clicked(move |_| {
            if let Some(panel) = panel.upgrade() {
                panel.preview.set_markdown_mode(mode);
                panel.header.show_mode(panel.preview.markdown_mode());
            }
        });
    }

    fn replace_files(&self, files: RecentFiles) {
        let focus_in_list = self
            .root
            .root()
            .and_downcast::<gtk4::Window>()
            .and_then(|window| gtk4::prelude::RootExt::focus(&window))
            .is_some_and(|focus| focus == self.list || focus.is_ancestor(&self.list));
        let selected = self
            .list
            .selected_row()
            .and_then(|row| usize::try_from(row.index()).ok())
            .and_then(|index| self.files.borrow().iter().nth(index).cloned());
        while let Some(row) = self.list.row_at_index(0) {
            self.list.remove(&row);
        }
        let mut selected_index = 0;
        for (index, file) in files.iter().enumerate() {
            if selected.as_ref() == Some(file) {
                selected_index = index;
            }
            self.list.append(&file_row(file.as_path()));
        }
        if let Ok(index) = i32::try_from(selected_index) {
            self.list.select_row(self.list.row_at_index(index).as_ref());
        }
        let session = self.session_name.borrow();
        self.subtitle.set_label(
            &session
                .as_ref()
                .map_or_else(String::new, |name| format!("{} in {name}", files.len())),
        );
        self.empty.set_label(if session.is_some() {
            "Files mentioned by this session will appear here, newest first."
        } else {
            "Recent files are available for sessions on this machine."
        });
        let count = session.as_ref().map(|_| files.len());
        drop(session);
        self.files.replace(files);
        if focus_in_list {
            self.focus_list();
        }
        (self.on_count)(count);
    }

    fn open_file(self: &Rc<Self>, path: AbsoluteFilePath) {
        let Some(request) = self.state.borrow_mut().select(path) else {
            return;
        };
        abort_task(&self.reading);
        self.header.show_path(request.path());
        self.preview.show_loading();
        self.pages.set_visible_child_name(PAGE_FILE);
        self.header.back.grab_focus();
        let read = self.reader.read(request.path().clone());
        let panel = Rc::downgrade(self);
        self.reading
            .replace(Some(glib::spawn_future_local(async move {
                let result = read.await;
                let Some(panel) = panel.upgrade() else {
                    return;
                };
                if !panel.state.borrow().is_current(&request) {
                    return;
                }
                match result {
                    Ok(preview) => {
                        panel.header.show_metadata(&preview);
                        panel.preview.show(preview);
                        panel.header.show_mode(panel.preview.markdown_mode());
                    }
                    Err(error) => panel.preview.show_failure(&error),
                }
            })));
    }

    fn show_list(&self) {
        abort_task(&self.reading);
        self.state.borrow_mut().show_list();
        self.preview.show_loading();
        self.pages.set_visible_child_name(PAGE_LIST);
    }

    fn back(&self) {
        self.show_list();
        self.focus_list();
    }

    fn focus_list(&self) {
        if let Some(row) = self.list.selected_row() {
            row.grab_focus();
        } else {
            self.root.grab_focus();
        }
    }

    fn follow_link(self: &Rc<Self>, link: MarkdownLink) {
        match link {
            MarkdownLink::File(path) => {
                if let Ok(path) = AbsoluteFilePath::try_new(path) {
                    self.open_file(path);
                }
            }
            MarkdownLink::Web(url) => open_web_link(self, url.as_str()),
            MarkdownLink::Anchor(_) => {}
        }
    }
}

fn linked_preview(panel: Weak<QuickReadPanel>) -> Rc<FilePreviewView> {
    FilePreviewView::new(Rc::new(move |link| {
        if let Some(panel) = panel.upgrade() {
            panel.follow_link(link);
        }
    }))
}

async fn follow_recent_files(
    panel: Weak<QuickReadPanel>,
    tab: NativeTabId,
    mut recent_files: watch::Receiver<RecentFiles>,
) {
    while recent_files.changed().await.is_ok() {
        let files = recent_files.borrow_and_update().clone();
        let Some(panel) = panel.upgrade() else {
            return;
        };
        if panel.state.borrow().tab() != Some(tab) {
            return;
        }
        panel.replace_files(files);
    }
}

fn open_web_link(panel: &QuickReadPanel, uri: &str) {
    let window = panel.root.root().and_downcast::<gtk4::Window>();
    gtk4::UriLauncher::new(uri).launch(window.as_ref(), None::<&gio::Cancellable>, move |result| {
        if let Err(error) = result {
            eprintln!("opening a preview link: {error}");
        }
    });
}

impl Drop for QuickReadPanel {
    fn drop(&mut self) {
        for task in [&mut self.following, &mut self.reading] {
            if let Some(task) = task.get_mut().take() {
                task.abort();
            }
        }
    }
}

impl crate::side_panel_view::SlotPanel for QuickReadPanel {
    fn widget(&self) -> gtk4::Widget {
        self.widget().clone().upcast()
    }

    fn opened(&self) {
        self.opened();
    }

    fn closed(&self) {
        self.closed();
    }
}

fn abort_task(task: &RefCell<Option<glib::JoinHandle<()>>>) {
    if let Some(task) = task.borrow_mut().take() {
        task.abort();
    }
}

fn file_row(path: &std::path::Path) -> gtk4::Box {
    let name = path
        .file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy();
    let directory = path
        .parent()
        .map_or_else(String::new, |parent| parent.display().to_string());
    let text = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Vertical)
        .spacing(2)
        .hexpand(true)
        .build();
    text.append(
        &gtk4::Label::builder()
            .label(name.as_ref())
            .xalign(0.0)
            .ellipsize(pango::EllipsizeMode::End)
            .css_classes(["quick-read-filename"])
            .build(),
    );
    text.append(
        &gtk4::Label::builder()
            .label(&directory)
            .xalign(0.0)
            .ellipsize(pango::EllipsizeMode::Start)
            .css_classes(["quick-read-directory"])
            .build(),
    );
    let row = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(11)
        .tooltip_text(path.display().to_string())
        .css_classes(["quick-read-file"])
        .build();
    let icon = gtk4::Image::from_icon_name(file_icon(path));
    icon.add_css_class("quick-read-file-icon");
    row.append(&icon);
    row.append(&text);
    let hint = gtk4::Label::builder()
        .label("Open  Enter")
        .css_classes(["quick-read-open-hint"])
        .build();
    row.append(&hint);
    row
}
