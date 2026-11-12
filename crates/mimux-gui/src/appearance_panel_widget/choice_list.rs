//! A font or theme list expanded in place under its row: a search field over the matches, each
//! with its theme swatch or set in its own font, the chosen one ticked and Ghostty's marked.
//!
//! Rows stay built by name while a search hides them, so typing filters and orders the rows it
//! built before instead of building every match again, each in its own font.

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use gtk4::{glib, prelude::*};
use mimux_gui::{
    appearance_choices::ThemeChoice,
    appearance_panel::{AppearanceCommand, CHOICE_ROWS_MAX, ChoiceListView, QUERY_CHARS_MAX},
};
use mimux_models::ghostty::{FontFamily, ThemeSwatch};

use super::{CommandSender, swatch::theme_swatch};
use crate::widget_parts::set_class;

/// The list's height before it scrolls, about seven rows.
const LIST_HEIGHT_MAX_PX: i32 = 260;
/// Rows kept built, shown or hidden; past this the hidden ones go.
const DRAWN_ROWS_MAX: usize = 2 * CHOICE_ROWS_MAX;

pub(super) struct ChoiceList {
    root: gtk4::Box,
    search: gtk4::SearchEntry,
    scroller: gtk4::ScrolledWindow,
    list: gtk4::ListBox,
    status: gtk4::Label,
    /// Shared with the list's filter, order, and activation.
    rows: Rc<RefCell<DrawnRows>>,
    /// The chosen row the list last scrolled to, so a redraw that chose no other row leaves the
    /// scroll where the user put it.
    revealed: RefCell<Option<gtk4::ListBoxRow>>,
}

/// The rows built so far, by name.
#[derive(Default)]
struct DrawnRows {
    by_name: HashMap<String, DrawnRow>,
    /// Where each shown row stands; the list hides a row absent here.
    positions: HashMap<gtk4::ListBoxRow, usize>,
}

#[derive(Clone)]
struct DrawnRow {
    row: gtk4::ListBoxRow,
    tick: gtk4::Image,
    ghostty: gtk4::Label,
    /// The colors the row's swatch shows, for a theme.
    swatch: Option<ThemeSwatch>,
    command: AppearanceCommand,
}

/// A row's content: the name, and for a theme its swatch.
struct RowContent<'a> {
    name: &'a str,
    swatch: Option<&'a ThemeSwatch>,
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
        let rows: Rc<RefCell<DrawnRows>> = Rc::default();
        list.set_filter_func({
            let rows = Rc::clone(&rows);
            move |row| rows.borrow().positions.contains_key(row)
        });
        list.set_sort_func({
            let rows = Rc::clone(&rows);
            move |left, right| {
                let rows = rows.borrow();
                let position = |row| rows.positions.get(row).copied().unwrap_or(usize::MAX);
                position(left).cmp(&position(right)).into()
            }
        });
        list.connect_row_activated({
            let send = Rc::clone(send);
            let rows = Rc::clone(&rows);
            move |_, row| activate(&rows, &send, row)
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
            rows,
            revealed: RefCell::default(),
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
        self.revealed.replace(None);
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
        self.show(view, rows);
    }

    pub(super) fn show_themes(&self, view: &ChoiceListView<ThemeChoice>) {
        let rows = view.rows.iter().map(|row| RowContent {
            name: row.choice.theme.as_ref(),
            swatch: Some(&row.choice.swatch),
            font: None,
            ghostty: row.ghostty,
            chosen: row.chosen,
            command: AppearanceCommand::ChooseTheme(row.choice.theme.clone()),
        });
        self.show(view, rows);
    }

    /// Draws `rows`, the content of `view`'s rows, building only rows it has not built.
    fn show<'a, T>(&self, view: &ChoiceListView<T>, rows: impl Iterator<Item = RowContent<'a>>) {
        self.root.set_visible(true);
        if self.search.text() != view.query {
            let query: String = view.query.chars().take(QUERY_CHARS_MAX).collect();
            self.search.set_text(&query);
        }
        let rows: Vec<RowContent<'a>> = rows.collect();
        if self.place(&rows) {
            // The chosen row may have moved.
            self.revealed.replace(None);
        }
        let mut chosen = None;
        let drawn = self.rows.borrow();
        for content in &rows {
            let Some(drawn) = drawn.by_name.get(content.name) else {
                continue;
            };
            drawn.tick.set_visible(content.chosen);
            drawn.ghostty.set_visible(content.ghostty);
            set_class(&drawn.row, "chosen", content.chosen);
            if content.chosen {
                chosen = Some(drawn.row.clone());
            }
        }
        drop(drawn);
        let status = if view.loading {
            Some("Reading the list…".to_owned())
        } else if let Some(failure) = &view.failure {
            Some(failure.clone())
        } else if rows.is_empty() {
            Some("Nothing matches".to_owned())
        } else {
            let more = view.more;
            (more > 0).then(|| format!("{more} more; type to narrow the list"))
        };
        set_class(&self.status, "failure", view.failure.is_some());
        self.status.set_visible(status.is_some());
        self.status.set_label(status.as_deref().unwrap_or_default());
        self.scroller.set_visible(!rows.is_empty());
        if let Some(chosen) = &chosen
            && self.revealed.borrow().as_ref() != Some(chosen)
        {
            reveal_later(&self.scroller, chosen);
        }
        self.revealed.replace(chosen);
    }

    /// Shows the rows of `rows` in their order and hides the rest, building the rows missing or
    /// whose swatch changed, and returns whether the rows shown or their order changed. The list's
    /// filter and order read the rows, so they are not borrowed while the list changes.
    fn place(&self, rows: &[RowContent<'_>]) -> bool {
        let built: Vec<(String, DrawnRow)> = {
            let drawn = self.rows.borrow();
            rows.iter()
                .filter(|content| {
                    drawn
                        .by_name
                        .get(content.name)
                        .is_none_or(|drawn| drawn.swatch.as_ref() != content.swatch)
                })
                .map(|content| (content.name.to_owned(), choice_row(content)))
                .collect()
        };
        let (replaced, moved): (Vec<gtk4::ListBoxRow>, bool) = {
            let mut guard = self.rows.borrow_mut();
            let drawn = &mut *guard;
            let replaced = built
                .iter()
                .filter_map(|(name, built)| {
                    drawn
                        .by_name
                        .insert(name.clone(), built.clone())
                        .map(|replaced| replaced.row)
                })
                .collect();
            let positions: HashMap<gtk4::ListBoxRow, usize> = rows
                .iter()
                .enumerate()
                .filter_map(|(position, content)| {
                    Some((drawn.by_name.get(content.name)?.row.clone(), position))
                })
                .collect();
            let moved = drawn.positions != positions;
            drawn.positions = positions;
            (replaced, moved)
        };
        for row in &replaced {
            self.list.remove(row);
        }
        for (_, built) in &built {
            self.list.append(&built.row);
        }
        if moved {
            self.list.invalidate_filter();
            self.list.invalidate_sort();
            self.drop_hidden_rows_past_the_bound();
        }
        moved
    }

    fn drop_hidden_rows_past_the_bound(&self) {
        let hidden: Vec<gtk4::ListBoxRow> = {
            let mut drawn = self.rows.borrow_mut();
            if drawn.by_name.len() <= DRAWN_ROWS_MAX {
                return;
            }
            let DrawnRows { by_name, positions } = &mut *drawn;
            by_name
                .extract_if(|_, drawn| !positions.contains_key(&drawn.row))
                .map(|(_, drawn)| drawn.row)
                .collect()
        };
        for row in &hidden {
            self.list.remove(row);
        }
    }
}

/// Sends the command of the activated `row`, after the borrow ends, since the command redraws.
fn activate(rows: &RefCell<DrawnRows>, send: &CommandSender, row: &gtk4::ListBoxRow) {
    let command = rows
        .borrow()
        .by_name
        .values()
        .find(|drawn| drawn.row == *row)
        .map(|drawn| drawn.command.clone());
    if let Some(command) = command {
        send(command);
    }
}

fn choice_row(content: &RowContent<'_>) -> DrawnRow {
    let line = gtk4::Box::builder()
        .orientation(gtk4::Orientation::Horizontal)
        .spacing(10)
        .build();
    if let Some(swatch) = content.swatch {
        line.append(&theme_swatch(swatch));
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
    let ghostty = gtk4::Label::builder()
        .label("Ghostty’s")
        .visible(false)
        .css_classes(["appearance-choice-ghostty"])
        .build();
    line.append(&ghostty);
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
    DrawnRow {
        row,
        tick,
        ghostty,
        swatch: content.swatch.cloned(),
        command: content.command.clone(),
    }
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

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

    use mimux_gui::appearance_panel::ChoiceRowView;

    use super::*;

    fn fonts(names: &[&str]) -> ChoiceListView<FontFamily> {
        ChoiceListView {
            query: String::new(),
            rows: names
                .iter()
                .map(|name| ChoiceRowView {
                    choice: FontFamily::try_new((*name).to_owned()).unwrap(),
                    chosen: false,
                    ghostty: false,
                })
                .collect(),
            more: 0,
            loading: false,
            failure: None,
        }
    }

    /// The rows the list shows, in its order, with their names.
    fn shown(list: &ChoiceList) -> Vec<(String, gtk4::ListBoxRow)> {
        let drawn = list.rows.borrow();
        (0..)
            .map_while(|index| list.list.row_at_index(index))
            .filter(WidgetExt::is_child_visible)
            .map(|row| {
                let (name, _) = drawn
                    .by_name
                    .iter()
                    .find(|(_, drawn)| drawn.row == row)
                    .unwrap();
                (name.clone(), row)
            })
            .collect()
    }

    fn names(rows: &[(String, gtk4::ListBoxRow)]) -> Vec<&str> {
        rows.iter().map(|(name, _)| name.as_str()).collect()
    }

    #[test]
    #[ignore = "requires GTK on a private display"]
    fn a_search_shows_its_matches_in_order_and_shows_the_rows_it_hid_again_unbuilt() {
        gtk4::init().unwrap();
        let commands: Rc<RefCell<Vec<AppearanceCommand>>> = Rc::default();
        let send: CommandSender = Rc::new({
            let commands = Rc::clone(&commands);
            move |command| commands.borrow_mut().push(command)
        });
        let list = ChoiceList::new("Search fonts", &send);
        // Activating a row asks its root for the focus.
        let window = gtk4::Window::builder().child(list.widget()).build();
        let every = ["Fixture Code", "Invented Mono", "Mono Invented"];

        list.show_fonts(&fonts(&every));
        let first = shown(&list);
        assert_eq!(names(&first), every);

        list.show_fonts(&fonts(&["Mono Invented", "Invented Mono"]));
        let searched = shown(&list);
        assert_eq!(names(&searched), ["Mono Invented", "Invented Mono"]);
        searched[1].1.activate();
        assert_eq!(
            *commands.borrow(),
            [AppearanceCommand::ChooseFont(
                FontFamily::try_new("Invented Mono".to_owned()).unwrap()
            )]
        );

        list.show_fonts(&fonts(&every));
        assert_eq!(shown(&list), first);
        list.show_fonts(&fonts(&[]));
        assert_eq!(shown(&list), []);
        window.destroy();
    }
}
