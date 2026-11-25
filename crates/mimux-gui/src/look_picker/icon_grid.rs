//! A searchable, categorized grid of the shared appearance catalog's icons, drawn in the look's
//! current color. The grid builds only the cells near the ones in view, so it scrolls through the
//! whole catalog. Typing searches from the field or the grid, Down goes from the field into the
//! grid and Up from its first row back, arrows move between cells, and Enter picks the cell, or
//! from the field the first match.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};

use gtk4::{gdk, gio, glib, prelude::*};
use mimux_gui::key_classes::{is_plain, main_key};
use mimux_models::{
    appearance_icons::{
        AppearanceIcon,
        search::{AppearanceIconCategory, AppearanceIconSearch},
    },
    rgb_color::RgbColor,
};

use crate::{appearance_icon::AppearanceIconImage, widget_parts::set_class};

const COLUMNS_MIN: u32 = 4;
const COLUMNS_MAX: u32 = 14;
const ICON_PX: i32 = 22;
const CELL_PX: i32 = 40;
/// The rows a grid of the widest card shows.
const ROWS_SHOWN: u32 = 6;
/// As tall as two rows, which a short card shrinks the grid to.
const GRID_HEIGHT_MIN_PX: i32 = 88;
const QUERY_CHARS_MAX: i32 = 64;
/// As wide as the whole catalog's count, so the search field keeps its width.
const MATCH_COUNT_CHARS: i32 = 10;

pub(crate) struct IconGrid {
    root: gtk4::Box,
    search: gtk4::SearchEntry,
    categories: Vec<(AppearanceIconCategory, gtk4::ToggleButton)>,
    view: gtk4::GridView,
    scroller: gtk4::ScrolledWindow,
    empty: gtk4::Label,
    match_count: gtk4::Label,
    icons: Vec<(AppearanceIcon, glib::BoxedAnyObject)>,
    shown: gio::ListStore,
    cells: Rc<GridCells>,
    picked: Box<dyn Fn(AppearanceIcon)>,
}

/// The cells the grid keeps built, and what they draw.
struct GridCells {
    built: RefCell<HashMap<gtk4::ListItem, IconCell>>,
    selected: Cell<Option<AppearanceIcon>>,
    color: Cell<RgbColor>,
    /// Who else uses an icon in the current color, which keeps it from being picked.
    taken: RefCell<HashMap<AppearanceIcon, String>>,
}

struct IconCell {
    tile: gtk4::Box,
    image: AppearanceIconImage,
}

impl IconGrid {
    /// A grid of `icons`, in their order, that tells `picked` each one the owner picks.
    pub(crate) fn new(
        icons: impl IntoIterator<Item = AppearanceIcon>,
        picked: impl Fn(AppearanceIcon) + 'static,
    ) -> Rc<Self> {
        let cells = Rc::new(GridCells {
            built: RefCell::default(),
            selected: Cell::new(None),
            color: Cell::new(RgbColor::from_rgb(255, 255, 255)),
            taken: RefCell::default(),
        });
        let shown = gio::ListStore::new::<glib::BoxedAnyObject>();
        let view = gtk4::GridView::builder()
            .model(&gtk4::NoSelection::new(Some(shown.clone())))
            .factory(&cell_factory(&cells))
            .min_columns(COLUMNS_MIN)
            .max_columns(COLUMNS_MAX)
            .single_click_activate(true)
            .tab_behavior(gtk4::ListTabBehavior::All)
            .css_classes(["icon-grid"])
            .build();
        view.update_property(&[gtk4::accessible::Property::Label("Icons")]);
        let search = gtk4::SearchEntry::builder()
            .placeholder_text("Search icons")
            .css_classes(["look-search"])
            .build();
        search.set_key_capture_widget(Some(&view));
        if let Some(text) = search.delegate().and_downcast::<gtk4::Text>() {
            text.set_max_length(QUERY_CHARS_MAX);
        }
        let match_count = gtk4::Label::builder()
            .xalign(1.0)
            .width_chars(MATCH_COUNT_CHARS)
            .css_classes(["look-caption"])
            .build();
        let categories = category_buttons();
        let filters = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Horizontal)
            .spacing(6)
            .build();
        search.set_hexpand(true);
        filters.append(&search);
        for (_, button) in &categories {
            filters.append(button);
        }
        filters.append(&match_count);
        let empty = gtk4::Label::builder()
            .justify(gtk4::Justification::Center)
            .wrap(true)
            .can_target(false)
            .visible(false)
            .css_classes(["look-empty"])
            .build();
        let scroller = gtk4::ScrolledWindow::builder()
            .hscrollbar_policy(gtk4::PolicyType::Never)
            .min_content_height(GRID_HEIGHT_MIN_PX)
            .vexpand(true)
            .child(&view)
            .build();
        let body = gtk4::Overlay::builder().child(&scroller).build();
        body.add_overlay(&empty);
        let root = gtk4::Box::builder()
            .orientation(gtk4::Orientation::Vertical)
            .spacing(10)
            .build();
        root.append(&filters);
        root.append(&body);
        let grid = Rc::new(Self {
            root,
            search,
            categories,
            view,
            scroller,
            empty,
            match_count,
            icons: icons
                .into_iter()
                .map(|icon| (icon, glib::BoxedAnyObject::new(icon)))
                .collect(),
            shown,
            cells,
            picked: Box::new(picked),
        });
        grid.filter();
        grid.connect();
        grid
    }

    pub(crate) const fn widget(&self) -> &gtk4::Box {
        &self.root
    }

    /// Marks `selected` and draws every icon in `color`; an icon in `taken` shows who uses it in
    /// that color and cannot be picked.
    pub(crate) fn show(
        &self,
        selected: Option<AppearanceIcon>,
        color: RgbColor,
        taken: HashMap<AppearanceIcon, String>,
    ) {
        self.cells.selected.set(selected);
        self.cells.color.set(color);
        self.cells.taken.replace(taken);
        for (item, cell) in &*self.cells.built.borrow() {
            self.cells.draw(item, cell);
        }
    }

    /// Clears the search and category and scrolls to the selected icon, as the grid opens.
    pub(crate) fn reset(&self) {
        self.clear_search();
        if let Some((_, all)) = self.categories.first() {
            all.set_active(true);
        }
        let selected = self.cells.selected.get();
        if let Some(position) = self
            .icons
            .iter()
            .position(|(icon, _)| Some(*icon) == selected)
            .and_then(|position| u32::try_from(position).ok())
            // A grid yet to lay out would scroll even a row in view to its top.
            .filter(|position| *position >= COLUMNS_MAX * ROWS_SHOWN)
        {
            self.view
                .scroll_to(position, gtk4::ListScrollFlags::NONE, None);
        }
    }

    /// Searches for `text`, as typing it does.
    pub(crate) fn search(&self, text: &str) {
        self.search.set_text(text);
        self.search.set_position(-1);
    }

    /// Empties the search field; `false` when it was empty.
    pub(crate) fn clear_search(&self) -> bool {
        let searched = !self.search.text().is_empty();
        self.search.set_text("");
        searched
    }

    pub(crate) fn searching(&self) -> bool {
        !self.search.text().is_empty()
    }

    /// Whether the focused search field holds text, which the field can undo.
    pub(crate) fn search_edited(&self) -> bool {
        self.searching()
            && self
                .search
                .state_flags()
                .contains(gtk4::StateFlags::FOCUS_WITHIN)
    }

    pub(crate) fn focus_search(&self) {
        self.search.grab_focus();
    }

    fn connect(self: &Rc<Self>) {
        self.search.connect_changed(glib::clone!(
            #[weak(rename_to = grid)]
            self,
            move |_| {
                grid.take_typing();
                grid.filter();
            }
        ));
        self.search.connect_activate(glib::clone!(
            #[weak(rename_to = grid)]
            self,
            move |search| {
                if !search.text().is_empty() {
                    grid.pick(0);
                }
            }
        ));
        for (_, button) in &self.categories {
            button.connect_toggled(glib::clone!(
                #[weak(rename_to = grid)]
                self,
                move |button| {
                    if button.is_active() {
                        grid.filter();
                    }
                }
            ));
        }
        self.view.connect_activate(glib::clone!(
            #[weak(rename_to = grid)]
            self,
            move |_, position| grid.pick(position)
        ));
        self.search.add_controller(on_plain_key(
            gdk::Key::Down,
            glib::clone!(
                #[weak(rename_to = grid)]
                self,
                #[upgrade_or]
                false,
                move || grid.enter_cells()
            ),
        ));
        self.view.add_controller(on_plain_key(
            gdk::Key::Up,
            glib::clone!(
                #[weak(rename_to = grid)]
                self,
                #[upgrade_or]
                false,
                move || grid.leave_cells()
            ),
        ));
    }

    /// Moves the keyboard to the search field once a key typed on a cell reached it, since the
    /// search may take the cell away.
    fn take_typing(&self) {
        if self.searching()
            && self
                .view
                .state_flags()
                .contains(gtk4::StateFlags::FOCUS_WITHIN)
        {
            self.focus_search();
            self.search.set_position(-1);
        }
    }

    /// Shows the icons the search and category hold, from the first.
    fn filter(&self) {
        let category = self
            .categories
            .iter()
            .find(|(_, button)| button.is_active())
            .map_or(AppearanceIconCategory::All, |(category, _)| *category);
        let text = self.search.text();
        let search = AppearanceIconSearch::new(&text, category);
        let found: Vec<_> = self
            .icons
            .iter()
            .filter(|(icon, _)| search.matches(icon.id(), icon.label()))
            .map(|(_, item)| item.clone())
            .collect();
        self.match_count.set_label(&match_count_label(found.len()));
        self.empty.set_visible(found.is_empty());
        // Without cells, the scroller itself would take the keyboard.
        self.scroller.set_can_focus(!found.is_empty());
        if found.is_empty() {
            let searched = text.trim();
            self.empty.set_label(&match category {
                AppearanceIconCategory::All => format!("No icon matches “{searched}”."),
                _ => format!("No icon matches “{searched}” here. All searches every icon."),
            });
        }
        self.shown.splice(0, self.shown.n_items(), &found);
        if !found.is_empty() {
            self.view.scroll_to(0, gtk4::ListScrollFlags::NONE, None);
        }
    }

    fn pick(&self, position: u32) {
        let Some(icon) = self.shown.item(position).as_ref().and_then(item_icon) else {
            return;
        };
        if !self.cells.taken.borrow().contains_key(&icon) {
            (self.picked)(icon);
        }
    }

    /// Moves the keyboard from the search field to the first cell.
    fn enter_cells(&self) -> bool {
        if self.shown.n_items() == 0 {
            return false;
        }
        // Scrolling moves the focus only within a focused grid, which then takes it at that cell.
        self.view.scroll_to(0, gtk4::ListScrollFlags::FOCUS, None);
        self.view.grab_focus()
    }

    /// Moves the keyboard from the first row back to the search field.
    fn leave_cells(&self) -> bool {
        let first_row = self
            .focused_position()
            .is_some_and(|position| position < self.columns());
        first_row && self.search.grab_focus()
    }

    /// How many columns the grid lays its cells out in at its width.
    fn columns(&self) -> u32 {
        u32::try_from(self.view.width() / CELL_PX)
            .unwrap_or(COLUMNS_MIN)
            .clamp(COLUMNS_MIN, COLUMNS_MAX)
    }

    fn focused_position(&self) -> Option<u32> {
        let focused = self.view.root()?.focus()?;
        self.cells
            .built
            .borrow()
            .iter()
            .find(|(_, cell)| cell.tile.parent().as_ref() == Some(&focused))
            .map(|(item, _)| item.position())
    }
}

impl GridCells {
    fn draw(&self, item: &gtk4::ListItem, cell: &IconCell) {
        let Some(icon) = item.item().as_ref().and_then(item_icon) else {
            return;
        };
        let taken = self.taken.borrow();
        let taken_by = taken.get(&icon);
        let selected = self.selected.get() == Some(icon);
        cell.image.show(icon, self.color.get());
        set_class(&cell.tile, "selected", selected);
        set_class(&cell.tile, "taken", taken_by.is_some());
        let name = taken_by.map_or_else(
            || icon.label().to_owned(),
            |taken_by| format!("{}, used by {taken_by}", icon.label()),
        );
        cell.tile.set_tooltip_text(Some(&name));
        item.set_accessible_label(&name);
        item.set_accessible_description(if selected { "Selected" } else { "" });
        item.set_activatable(taken_by.is_none());
    }
}

fn cell_factory(cells: &Rc<GridCells>) -> gtk4::SignalListItemFactory {
    let factory = gtk4::SignalListItemFactory::new();
    factory.connect_setup({
        let cells = Rc::clone(cells);
        move |_, item| {
            let Some(item) = item.downcast_ref::<gtk4::ListItem>() else {
                return;
            };
            let cell = IconCell::new();
            item.set_child(Some(&cell.tile));
            cells.built.borrow_mut().insert(item.clone(), cell);
        }
    });
    factory.connect_bind({
        let cells = Rc::clone(cells);
        move |_, item| {
            if let Some(item) = item.downcast_ref::<gtk4::ListItem>()
                && let Some(cell) = cells.built.borrow().get(item)
            {
                cells.draw(item, cell);
            }
        }
    });
    factory.connect_teardown({
        let cells = Rc::clone(cells);
        move |_, item| {
            if let Some(item) = item.downcast_ref::<gtk4::ListItem>() {
                cells.built.borrow_mut().remove(item);
            }
        }
    });
    factory
}

impl IconCell {
    fn new() -> Self {
        let image = AppearanceIconImage::new(ICON_PX);
        image.widget().set_hexpand(true);
        image.widget().set_halign(gtk4::Align::Center);
        let tile = gtk4::Box::builder()
            .width_request(CELL_PX)
            .height_request(CELL_PX)
            .halign(gtk4::Align::Center)
            .css_classes(["icon-cell"])
            .build();
        tile.append(image.widget());
        Self { tile, image }
    }
}

fn item_icon(item: &glib::Object) -> Option<AppearanceIcon> {
    let item = item.downcast_ref::<glib::BoxedAnyObject>()?;
    Some(*item.borrow::<AppearanceIcon>())
}

/// A chip per category, All chosen.
fn category_buttons() -> Vec<(AppearanceIconCategory, gtk4::ToggleButton)> {
    let mut group: Option<gtk4::ToggleButton> = None;
    AppearanceIconCategory::ALL
        .into_iter()
        .map(|category| {
            let button = gtk4::ToggleButton::builder()
                .label(category_label(category))
                .active(category == AppearanceIconCategory::All)
                .css_classes(["look-chip"])
                .build();
            match &group {
                Some(first) => button.set_group(Some(first)),
                None => group = Some(button.clone()),
            }
            (category, button)
        })
        .collect()
}

const fn category_label(category: AppearanceIconCategory) -> &'static str {
    match category {
        AppearanceIconCategory::All => "All",
        AppearanceIconCategory::Gaming => "Gaming",
        AppearanceIconCategory::Food => "Food",
        AppearanceIconCategory::Animals => "Animals",
        AppearanceIconCategory::Build => "Build",
    }
}

fn match_count_label(count: usize) -> String {
    match count {
        1 => "1 icon".to_owned(),
        _ => format!("{count} icons"),
    }
}

/// Runs `handle` on `key` without modifiers before the widget does; the key goes no further when
/// it returns `true`.
fn on_plain_key(key: gdk::Key, handle: impl Fn() -> bool + 'static) -> gtk4::EventControllerKey {
    let keys = gtk4::EventControllerKey::new();
    keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
    keys.connect_key_pressed(move |_, pressed, _, modifiers| {
        if is_plain(modifiers) && main_key(pressed) == key && handle() {
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });
    keys
}

#[cfg(test)]
mod tests;
