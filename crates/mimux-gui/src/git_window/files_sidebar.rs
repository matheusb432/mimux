//! The Files sidebar: the shown tab's changed files with their status and review mark, their
//! line totals and review progress, and the filters and order the list and the diff follow.

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};

use gtl_models::{
    diffs::{ExtensionFilter, ExtensionFilterMode, FileExtensions},
    settings::DiffFilesSort,
};
use gtl_wire::viewer::{ViewerAppliedExtensionFilter, ViewerFileStatus, ViewerFileSummary};
use libadwaita::prelude::*;
use mimux_gui::git_viewer::{
    file_filter::FileFilters,
    labels::{file_status_letter, plural},
};

use super::{diff_page::DiffPage, on, segmented::Segmented};

pub(super) struct FilesSidebar {
    root: gtk4::Box,
    count: gtk4::Label,
    totals: gtk4::Label,
    reviewed: gtk4::Label,
    sort: Segmented,
    text: gtk4::SearchEntry,
    added: gtk4::ToggleButton,
    removed: gtk4::ToggleButton,
    modified: gtk4::ToggleButton,
    unreviewed: gtk4::CheckButton,
    extension_mode: Segmented,
    extensions: gtk4::Entry,
    hidden: gtk4::Label,
    clear: gtk4::Button,
    list: gtk4::ListBox,
    page: Weak<DiffPage>,
    shown: RefCell<Vec<ViewerFileSummary>>,
    syncing: Cell<bool>,
}

impl FilesSidebar {
    pub(super) fn new(page: Weak<DiffPage>) -> Rc<Self> {
        let root = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
        root.add_css_class("git-sidebar");
        root.set_size_request(240, -1);
        let header = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let title = gtk4::Label::new(Some("Files"));
        title.add_css_class("heading");
        let count = gtk4::Label::new(None);
        count.add_css_class("git-pill");
        let sort = Segmented::from_labels(&["By path", "By changes"]);
        sort.set_tooltip_text(Some("Sort files"));
        sort.widget().set_hexpand(true);
        sort.widget().set_halign(gtk4::Align::End);
        header.append(&title);
        header.append(&count);
        header.append(sort.widget());
        let totals = gtk4::Label::new(None);
        totals.set_xalign(0.0);
        totals.set_use_markup(true);
        let reviewed = gtk4::Label::new(None);
        reviewed.set_xalign(0.0);
        reviewed.add_css_class("dim-label");

        let text = gtk4::SearchEntry::new();
        text.set_placeholder_text(Some("Text in files"));
        let kinds = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
        kinds.add_css_class("linked");
        let added = gtk4::ToggleButton::with_label("Added");
        let removed = gtk4::ToggleButton::with_label("Removed");
        let modified = gtk4::ToggleButton::with_label("Modified");
        modified.set_tooltip_text(Some("Includes renamed files"));
        for toggle in [&added, &removed, &modified] {
            toggle.set_active(true);
            toggle.set_hexpand(true);
            kinds.append(toggle);
        }
        let unreviewed = gtk4::CheckButton::with_label("Unreviewed files only");
        let extension_row = gtk4::Box::new(gtk4::Orientation::Vertical, 4);
        let extension_mode = Segmented::from_labels(&["Hide", "Show only"]);
        extension_mode.set_tooltip_text(Some("Hide or show only files with these extensions"));
        let extensions = gtk4::Entry::new();
        extensions.set_placeholder_text(Some("Extensions, such as lock, md"));
        extensions.set_hexpand(true);
        extension_row.append(extension_mode.widget());
        extension_row.append(&extensions);
        let status = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
        let hidden = gtk4::Label::new(None);
        hidden.add_css_class("warning");
        hidden.set_hexpand(true);
        hidden.set_xalign(0.0);
        let clear = gtk4::Button::with_label("Clear filters");
        clear.add_css_class("flat");
        status.append(&hidden);
        status.append(&clear);

        let list = gtk4::ListBox::new();
        list.add_css_class("navigation-sidebar");
        list.set_selection_mode(gtk4::SelectionMode::Single);
        let scrolled = gtk4::ScrolledWindow::builder()
            .child(&list)
            .vexpand(true)
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .build();
        for widget in [
            header.upcast_ref::<gtk4::Widget>(),
            totals.upcast_ref(),
            reviewed.upcast_ref(),
            text.upcast_ref(),
            kinds.upcast_ref(),
            unreviewed.upcast_ref(),
            extension_row.upcast_ref(),
            status.upcast_ref(),
            scrolled.upcast_ref(),
        ] {
            root.append(widget);
        }
        let sidebar = Rc::new(Self {
            root,
            count,
            totals,
            reviewed,
            sort,
            text,
            added,
            removed,
            modified,
            unreviewed,
            extension_mode,
            extensions,
            hidden,
            clear,
            list,
            page,
            shown: RefCell::default(),
            syncing: Cell::new(false),
        });
        sidebar.connect();
        sidebar
    }

    pub(super) fn widget(&self) -> &gtk4::Box {
        &self.root
    }

    fn connect(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        let filters_changed = move || {
            if let Some(sidebar) = weak.upgrade()
                && !sidebar.syncing.get()
                && let Some(page) = sidebar.page.upgrade()
            {
                page.set_filters(sidebar.filters());
            }
        };
        for toggle in [&self.added, &self.removed, &self.modified] {
            let changed = filters_changed.clone();
            toggle.connect_toggled(move |_| changed());
        }
        let changed = filters_changed.clone();
        self.unreviewed.connect_toggled(move |_| changed());
        let weak = Rc::downgrade(self);
        self.text.connect_search_changed(move |entry| {
            if let Some(sidebar) = weak.upgrade()
                && !sidebar.syncing.get()
                && let Some(page) = sidebar.page.upgrade()
                && let Some(controller) = page.page_controller()
            {
                page.set_filters(sidebar.filters());
                page.search_text(&controller, &entry.text());
            }
        });
        let sort_changed = on(Rc::downgrade(self), Self::sort_changed);
        self.sort.connect_selected_notify(move |_| sort_changed());
        let weak = Rc::downgrade(self);
        let apply_extensions = move || {
            if let Some(sidebar) = weak.upgrade()
                && !sidebar.syncing.get()
                && let Some(page) = sidebar.page.upgrade()
            {
                page.set_extension_filter(sidebar.extension_filter());
            }
        };
        let apply = apply_extensions.clone();
        self.extensions.connect_activate(move |_| apply());
        self.extension_mode
            .connect_selected_notify(move |_| apply_extensions());
        let clear = on(Rc::downgrade(self), |sidebar| sidebar.clear_filters());
        self.clear.connect_clicked(move |_| clear());
        let weak = Rc::downgrade(self);
        self.list.connect_row_activated(move |_, row| {
            if let Some(sidebar) = weak.upgrade()
                && let Some(page) = sidebar.page.upgrade()
                && let Ok(index) = usize::try_from(row.index())
            {
                page.show_file(index);
            }
        });
    }

    fn sort_changed(self: &Rc<Self>) {
        if self.syncing.get() {
            return;
        }
        let Some(page) = self.page.upgrade() else {
            return;
        };
        page.set_files_sort(if self.sort.selected() == 1 {
            DiffFilesSort::Changes
        } else {
            DiffFilesSort::Path
        });
    }

    fn clear_filters(&self) {
        let Some(page) = self.page.upgrade() else {
            return;
        };
        self.syncing.set(true);
        self.text.set_text("");
        for toggle in [&self.added, &self.removed, &self.modified] {
            toggle.set_active(true);
        }
        self.unreviewed.set_active(false);
        self.extensions.set_text("");
        self.syncing.set(false);
        page.set_filters(FileFilters::default());
        if let Some(controller) = page.page_controller() {
            page.search_text(&controller, "");
        }
        page.set_extension_filter(ExtensionFilter::default());
    }

    fn filters(&self) -> FileFilters {
        FileFilters {
            text: self.text.text().to_string(),
            added: self.added.is_active(),
            removed: self.removed.is_active(),
            modified: self.modified.is_active(),
            unreviewed_only: self.unreviewed.is_active(),
        }
    }

    fn extension_filter(&self) -> ExtensionFilter {
        let mode = if self.extension_mode.selected() == 1 {
            ExtensionFilterMode::Only
        } else {
            ExtensionFilterMode::Hide
        };
        let text = self.extensions.text();
        ExtensionFilter::new(
            mode,
            FileExtensions::new(
                text.split(|character: char| character == ',' || character.is_whitespace()),
            ),
        )
    }

    /// Sets the text filter from the find bar, which runs the same search.
    pub(super) fn set_text_filter(&self, query: &str) {
        if self.text.text() != query {
            self.syncing.set(true);
            self.text.set_text(query);
            self.syncing.set(false);
        }
    }

    /// Shows `shown` of the view's `all` files with the filters that chose them.
    pub(super) fn show(
        &self,
        all: &[ViewerFileSummary],
        shown: &[ViewerFileSummary],
        filters: &FileFilters,
        sort: DiffFilesSort,
        extension: Option<&ViewerAppliedExtensionFilter>,
    ) {
        self.syncing.set(true);
        self.sort
            .set_selected(u32::from(sort == DiffFilesSort::Changes));
        if self.text.text() != filters.text {
            self.text.set_text(&filters.text);
        }
        self.added.set_active(filters.added);
        self.removed.set_active(filters.removed);
        self.modified.set_active(filters.modified);
        self.unreviewed.set_active(filters.unreviewed_only);
        if let Some(extension) = extension {
            self.extension_mode.set_selected(u32::from(
                extension.filter.mode() == ExtensionFilterMode::Only,
            ));
            let listed: Vec<String> = Vec::<String>::from(extension.filter.extensions().clone());
            if !self.extensions.has_focus() {
                self.extensions.set_text(&listed.join(", "));
            }
        }
        self.syncing.set(false);

        self.count.set_text(&shown.len().to_string());
        let (added, removed) = shown.iter().fold((0, 0), |(added, removed), file| {
            (added + file.added.value(), removed + file.removed.value())
        });
        self.totals.set_markup(&format!(
            "<span foreground='#3fb950'>+{added}</span>  <span foreground='#f85149'>−{removed}</span>"
        ));
        let reviewable = all.iter().filter(|file| file.review.is_some()).count();
        let reviewed = all
            .iter()
            .filter(|file| file.review.as_ref().is_some_and(|review| review.reviewed))
            .count();
        self.reviewed.set_visible(reviewed > 0);
        self.reviewed
            .set_text(&format!("{reviewed}/{reviewable} reviewed"));
        let hidden_by_extension = extension.map_or(0, |extension| extension.hidden_paths.len());
        let hidden = all.len() - shown.len() + hidden_by_extension;
        let active = filters.is_active() || hidden_by_extension > 0;
        self.hidden.set_text(&if hidden > 0 {
            format!("{} hidden", plural(hidden as u64, "file", "files"))
        } else {
            String::new()
        });
        self.clear.set_visible(active);

        while let Some(row) = self.list.first_child() {
            self.list.remove(&row);
        }
        for file in shown {
            self.list.append(&file_row(file));
        }
        if shown.is_empty() {
            let empty = gtk4::Label::new(Some(if all.is_empty() && hidden_by_extension == 0 {
                "No changed files"
            } else if filters.unreviewed_only && !all.is_empty() {
                "All files reviewed, or hidden by the filters"
            } else {
                "No files match the filters"
            }));
            empty.add_css_class("dim-label");
            empty.set_margin_top(12);
            let row = gtk4::ListBoxRow::new();
            row.set_child(Some(&empty));
            row.set_activatable(false);
            row.set_selectable(false);
            self.list.append(&row);
        }
        self.shown.replace(shown.to_vec());
    }

    /// Marks the file shown at the top of the diff.
    pub(super) fn highlight(&self, file: Option<usize>) {
        match file
            .and_then(|file| i32::try_from(file).ok())
            .and_then(|index| self.list.row_at_index(index))
        {
            Some(row) => self.list.select_row(Some(&row)),
            None => self.list.unselect_all(),
        }
    }
}

fn file_row(file: &ViewerFileSummary) -> gtk4::ListBoxRow {
    let line = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    let status = gtk4::Label::new(Some(file_status_letter(file.status)));
    status.add_css_class("git-file-status");
    status.add_css_class(match file.status {
        ViewerFileStatus::Added => "git-add",
        ViewerFileStatus::Deleted => "git-delete",
        ViewerFileStatus::Renamed => "accent",
        ViewerFileStatus::Modified => "dim-label",
    });
    let path = file.path.to_string_lossy();
    let (directory, name) = path
        .rsplit_once('/')
        .map_or(("", path.as_ref()), |(directory, name)| (directory, name));
    let names = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    names.set_hexpand(true);
    let name_label = gtk4::Label::new(Some(name));
    name_label.set_xalign(0.0);
    name_label.set_ellipsize(gtk4::pango::EllipsizeMode::Middle);
    names.append(&name_label);
    if !directory.is_empty() {
        let directory_label = gtk4::Label::new(Some(directory));
        directory_label.set_xalign(0.0);
        directory_label.add_css_class("dim-label");
        directory_label.add_css_class("caption");
        directory_label.set_ellipsize(gtk4::pango::EllipsizeMode::Start);
        names.append(&directory_label);
    }
    line.append(&status);
    line.append(&names);
    if file.review.as_ref().is_some_and(|review| review.reviewed) {
        let check = gtk4::Image::from_icon_name("object-select-symbolic");
        check.add_css_class("git-add");
        check.set_tooltip_text(Some("Reviewed"));
        line.append(&check);
    }
    let row = gtk4::ListBoxRow::new();
    row.set_child(Some(&line));
    row.set_tooltip_text(Some(&path));
    row
}
