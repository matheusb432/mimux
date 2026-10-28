//! A font or theme list expanded in place under its row: a search field over the matches, each
//! with its theme swatch or set in its own font, the chosen one ticked and Ghostty's marked.

use std::{cell::RefCell, rc::Rc};

use gtk4::{glib, prelude::*};
use mimux_gui::{
    appearance_choices::ThemeChoice,
    appearance_panel::{AppearanceCommand, ChoiceListView, QUERY_CHARS_MAX},
};
use mimux_models::ghostty::FontFamily;

use super::{CommandSender, swatch::theme_swatch};

/// The list's height before it scrolls, about seven rows.
const LIST_HEIGHT_MAX_PX: i32 = 260;

pub(super) struct ChoiceList {
    root: gtk4::Box,
    search: gtk4::SearchEntry,
    scroller: gtk4::ScrolledWindow,
    list: gtk4::ListBox,
    status: gtk4::Label,
    rows: RefCell<Vec<DrawnRow>>,
    /// What activating each row asks.
    commands: Rc<RefCell<Vec<AppearanceCommand>>>,
}

struct DrawnRow {
    name: String,
    row: gtk4::ListBoxRow,
    tick: gtk4::Image,
}

/// A row's content: the name, and for a theme its swatch.
struct RowContent<'a> {
    name: &'a str,
    swatch: Option<gtk4::Overlay>,
    /// The font the name is set in.
    font: Option<&'a str>,
    ghostty: bool,
    chosen: bool,
    command: AppearanceCommand,
}

impl ChoiceList {
    pub(super) fn new(placeholder: &str, send: &CommandSender) -> Self {
        let search = gtk4::SearchEntry::builder()
            .placeholder_text(placeholder)
            .max_width_chars(1)
            .css_classes(["appearance-search"])
            .build();
        search.connect_changed({
            let send = Rc::clone(send);
            move |search| send(AppearanceCommand::Search(search.text().to_string()))
        });
        let list = gtk4::ListBox::builder()
            .selection_mode(gtk4::SelectionMode::None)
            .activate_on_single_click(true)
            .css_classes(["appearance-choices"])
            .build();
        let commands: Rc<RefCell<Vec<AppearanceCommand>>> = Rc::default();
        let activate_send = Rc::clone(send);
        let activate_commands = Rc::clone(&commands);
        list.connect_row_activated(move |_, row| {
            let command = usize::try_from(row.index())
                .ok()
                .and_then(|index| activate_commands.borrow().get(index).cloned());
            if let Some(command) = command {
                activate_send(command);
            }
        });
        let scroller = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .propagate_natural_height(true)
            .max_content_height(LIST_HEIGHT_MAX_PX)
            .child(&list)
            .build();
        let status = gtk4::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .visible(false)
            .css_classes(["appearance-choices-status"])
            .build();
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .visible(false)
            .css_classes(["appearance-sub"])
            .build();
        root.append(&search);
        root.append(&scroller);
        root.append(&status);
        Self {
            root,
            search,
            scroller,
            list,
            status,
            rows: RefCell::default(),
            commands,
        }
    }

    pub(super) const fn widget(&self) -> &gtk4::Box {
        &self.root
    }

    pub(super) const fn search(&self) -> &gtk4::SearchEntry {
        &self.search
    }

    pub(super) fn hide(&self) {
        self.root.set_visible(false);
    }

    pub(super) fn show_fonts(&self, view: &ChoiceListView<FontFamily>) {
        let rows = view.rows.iter().map(|row| RowContent {
            name: row.choice.as_ref(),
            swatch: None,
            font: Some(row.choice.as_ref()),
            ghostty: row.ghostty,
            chosen: row.chosen,
            command: AppearanceCommand::ChooseFont(row.choice.clone()),
        });
        self.show(view.query.as_str(), view.more, view.loading, rows);
    }

    pub(super) fn show_themes(&self, view: &ChoiceListView<ThemeChoice>) {
        // Swatches are built only for a list that changed, since an unchanged one keeps its rows.
        let changed = self.drawn_names()
            != view
                .rows
                .iter()
                .map(|row| row.choice.theme.to_string())
                .collect::<Vec<_>>();
        let rows = view.rows.iter().map(|row| {
            let name = row.choice.theme.as_ref();
            RowContent {
                name,
                swatch: changed.then(|| theme_swatch(&row.choice.swatch)),
                font: None,
                ghostty: row.ghostty,
                chosen: row.chosen,
                command: AppearanceCommand::ChooseTheme(row.choice.theme.clone()),
            }
        });
        self.show(view.query.as_str(), view.more, view.loading, rows);
    }

    fn drawn_names(&self) -> Vec<String> {
        self.rows
            .borrow()
            .iter()
            .map(|row| row.name.clone())
            .collect()
    }

    /// Draws `rows`, rebuilding the list only when its names changed.
    fn show<'a>(
        &self,
        query: &str,
        more: usize,
        loading: bool,
        rows: impl Iterator<Item = RowContent<'a>>,
    ) {
        self.root.set_visible(true);
        if self.search.text() != query {
            let query: String = query.chars().take(QUERY_CHARS_MAX).collect();
            self.search.set_text(&query);
        }
        let rows: Vec<RowContent<'a>> = rows.collect();
        let names: Vec<&str> = rows.iter().map(|row| row.name).collect();
        if self.drawn_names() != names {
            self.rebuild(&rows);
        }
        let mut chosen = None;
        for (drawn, content) in self.rows.borrow().iter().zip(&rows) {
            drawn.tick.set_visible(content.chosen);
            if content.chosen {
                drawn.row.add_css_class("chosen");
                chosen = Some(drawn.row.clone());
            } else {
                drawn.row.remove_css_class("chosen");
            }
        }
        let status = if loading {
            Some("Reading the list…".to_owned())
        } else if rows.is_empty() {
            Some("Nothing matches".to_owned())
        } else {
            (more > 0).then(|| format!("{more} more; type to narrow the list"))
        };
        self.status.set_visible(status.is_some());
        self.status.set_label(status.as_deref().unwrap_or_default());
        self.scroller.set_visible(!rows.is_empty());
        if let Some(chosen) = chosen {
            reveal_later(&self.scroller, &chosen);
        }
    }

    fn rebuild(&self, rows: &[RowContent<'_>]) {
        self.list.remove_all();
        let mut drawn = Vec::with_capacity(rows.len());
        for content in rows {
            let (row, tick) = choice_row(content);
            self.list.append(&row);
            drawn.push(DrawnRow {
                name: content.name.to_owned(),
                row,
                tick,
            });
        }
        *self.commands.borrow_mut() = rows.iter().map(|row| row.command.clone()).collect();
        *self.rows.borrow_mut() = drawn;
    }
}

fn choice_row(content: &RowContent<'_>) -> (gtk4::ListBoxRow, gtk4::Image) {
    let line = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(10)
        .build();
    if let Some(swatch) = &content.swatch {
        line.append(swatch);
    }
    let name = gtk4::Label::builder()
        .label(content.name)
        .xalign(0.0)
        .hexpand(true)
        .ellipsize(gtk4::pango::EllipsizeMode::End)
        .width_chars(4)
        .css_classes(["appearance-choice-name"])
        .build();
    if let Some(font) = content.font {
        name.set_attributes(Some(&font_attributes(font)));
    }
    line.append(&name);
    if content.ghostty {
        line.append(
            &gtk4::Label::builder()
                .label("Ghostty’s")
                .css_classes(["appearance-choice-ghostty"])
                .build(),
        );
    }
    let tick = gtk4::Image::builder()
        .icon_name("object-select-symbolic")
        .visible(false)
        .css_classes(["appearance-choice-tick"])
        .build();
    line.append(&tick);
    let row = gtk4::ListBoxRow::builder()
        .child(&line)
        .focusable(false)
        .css_classes(["appearance-choice"])
        .build();
    (row, tick)
}

fn font_attributes(family: &str) -> gtk4::pango::AttrList {
    let attributes = gtk4::pango::AttrList::new();
    attributes.insert(gtk4::pango::AttrString::new_family(family));
    attributes
}

/// Scrolls `scroller` to show `child` once the list is laid out.
pub(super) fn reveal_later(scroller: &gtk4::ScrolledWindow, child: &impl IsA<gtk4::Widget>) {
    let scroller = scroller.downgrade();
    let child = child.as_ref().downgrade();
    glib::idle_add_local_once(move || {
        if let (Some(scroller), Some(child)) = (scroller.upgrade(), child.upgrade()) {
            reveal(&scroller, &child);
        }
    });
}

/// Scrolls `scroller` the least that shows `child` whole.
pub(super) fn reveal(scroller: &gtk4::ScrolledWindow, child: &gtk4::Widget) {
    // Bounds within a viewport's child measure the scrolled content, as the adjustment does.
    let content = scroller
        .child()
        .and_then(|child| match child.downcast::<gtk4::Viewport>() {
            Ok(viewport) => viewport.child(),
            Err(child) => Some(child),
        });
    let Some(content) = content else {
        return;
    };
    let Some(bounds) = child.compute_bounds(&content) else {
        return;
    };
    let adjustment = scroller.vadjustment();
    let top = f64::from(bounds.y());
    let bottom = top + f64::from(bounds.height());
    let shown = adjustment.value();
    let page = adjustment.page_size();
    if top < shown {
        adjustment.set_value(top);
    } else if bottom > shown + page {
        adjustment.set_value(bottom - page);
    }
}
