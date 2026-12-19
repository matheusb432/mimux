use std::time::{Duration, Instant};

use mimux_gui::appearance_texture::TEXTURES_MAX;

use super::*;

const SETTLE_DURATION_MAX: Duration = Duration::from_secs(5);

/// Runs the main loop until `done`, for at most [`SETTLE_DURATION_MAX`].
fn settle(done: impl Fn() -> bool) -> bool {
    let context = glib::MainContext::default();
    let deadline = Instant::now() + SETTLE_DURATION_MAX;
    while !done() && Instant::now() < deadline {
        if !context.iteration(false) {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    done()
}

struct Opened {
    grid: Rc<IconGrid>,
    picked: Rc<RefCell<Vec<AppearanceIcon>>>,
    window: gtk4::Window,
}

impl Opened {
    fn new(icons: impl IntoIterator<Item = AppearanceIcon>) -> Self {
        gtk4::init().unwrap();
        let picked: Rc<RefCell<Vec<AppearanceIcon>>> = Rc::default();
        let grid = IconGrid::new(icons, {
            let picked = Rc::clone(&picked);
            move |icon| picked.borrow_mut().push(icon)
        });
        let window = gtk4::Window::builder()
            .default_width(640)
            .child(grid.widget())
            .build();
        window.present();
        let opened = Self {
            grid,
            picked,
            window,
        };
        assert!(settle(|| !opened.bound().is_empty()));
        opened
    }

    /// The icons of the cells built now, by position.
    fn bound(&self) -> Vec<AppearanceIcon> {
        let built = self.grid.cells.built.borrow();
        let mut bound: Vec<_> = built
            .keys()
            .filter_map(|item| Some((item.position(), item_icon(&item.item()?)?)))
            .collect();
        bound.sort_unstable_by_key(|(position, _)| *position);
        bound.into_iter().map(|(_, icon)| icon).collect()
    }

    fn tile(&self, icon: AppearanceIcon) -> gtk4::Box {
        let built = self.grid.cells.built.borrow();
        built
            .iter()
            .find(|(item, _)| item.item().as_ref().and_then(item_icon) == Some(icon))
            .map(|(_, cell)| cell.tile.clone())
            .unwrap()
    }
}

impl Drop for Opened {
    fn drop(&mut self) {
        self.window.destroy();
    }
}

fn icon(id: &str) -> AppearanceIcon {
    AppearanceIcon::find_by_id(id).unwrap()
}

#[test]
#[ignore = "requires GTK on a private display"]
fn the_whole_catalog_scrolls_through_no_more_cells_than_the_icon_cache_holds() {
    let opened = Opened::new(AppearanceIcon::all());
    let total = u32::try_from(AppearanceIcon::all().len()).unwrap();
    assert_eq!(opened.grid.shown.n_items(), total);
    for position in (0..total).step_by(200).chain([total - 1]) {
        opened
            .grid
            .view
            .scroll_to(position, gtk4::ListScrollFlags::NONE, None);
        let catalog: Vec<_> = AppearanceIcon::all().collect();
        let shown = catalog[usize::try_from(position).unwrap()];
        assert!(settle(|| opened.bound().contains(&shown)));
        let built = opened.grid.cells.built.borrow().len();
        assert!(built <= TEXTURES_MAX / 2, "{built} cells built");
    }
}

#[test]
#[ignore = "requires GTK on a private display"]
fn searching_and_categories_narrow_the_grid_and_enter_picks_the_first_match() {
    let opened = Opened::new(AppearanceIcon::all());
    opened.grid.search.set_text("roc");
    assert!(settle(|| opened.bound().contains(&icon("rocket"))));
    let matches = opened.bound();
    assert!(matches.len() < 60);
    opened.grid.search.emit_activate();
    assert_eq!(*opened.picked.borrow(), [matches[0]]);

    let (_, food) = opened
        .grid
        .categories
        .iter()
        .find(|(category, _)| *category == AppearanceIconCategory::Food)
        .unwrap();
    food.set_active(true);
    opened.grid.search.set_text("zzz");
    assert!(opened.grid.empty.is_visible());
    opened.grid.search.emit_activate();
    assert_eq!(
        opened.picked.borrow().len(),
        1,
        "nothing matches, so nothing is picked"
    );

    opened.grid.reset();
    assert_eq!(
        opened.grid.shown.n_items(),
        u32::try_from(AppearanceIcon::all().len()).unwrap()
    );
    assert!(!opened.grid.clear_search());
}

#[test]
#[ignore = "requires GTK on a private display"]
fn a_shown_look_marks_its_icon_and_keeps_a_taken_one_from_being_picked() {
    let opened = Opened::new(AppearanceIcon::distinct());
    let (selected, taken) = (icon("box"), icon("bug"));
    opened.grid.show(
        Some(selected),
        RgbColor::from_rgb(0x39, 0xa8, 0x9f),
        HashMap::from([(taken, "Work".to_owned())]),
    );
    assert!(opened.tile(selected).has_css_class("selected"));
    let taken_tile = opened.tile(taken);
    assert!(taken_tile.has_css_class("taken") && !taken_tile.has_css_class("selected"));
    assert_eq!(
        taken_tile.tooltip_text().as_deref(),
        Some("Bug, used by Work")
    );

    let position = |icon| {
        let icons = &opened.grid.icons;
        u32::try_from(
            icons
                .iter()
                .position(|(listed, _)| *listed == icon)
                .unwrap(),
        )
        .unwrap()
    };
    let view = &opened.grid.view;
    view.emit_by_name::<()>("activate", &[&position(taken)]);
    assert_eq!(*opened.picked.borrow(), []);
    view.emit_by_name::<()>("activate", &[&position(selected)]);
    assert_eq!(*opened.picked.borrow(), [selected]);
}

#[test]
#[ignore = "requires GTK on a private display"]
fn the_keyboard_moves_between_the_search_field_and_the_cells() {
    let opened = Opened::new(AppearanceIcon::all());
    opened.grid.focus_search();
    assert!(opened.grid.focused_position().is_none());
    assert!(opened.grid.enter_cells());
    assert!(settle(|| opened.grid.focused_position() == Some(0)));
    opened
        .grid
        .view
        .scroll_to(COLUMNS_MAX, gtk4::ListScrollFlags::FOCUS, None);
    assert!(settle(
        || opened.grid.focused_position() == Some(COLUMNS_MAX)
    ));
    assert!(!opened.grid.leave_cells(), "Up moves within the cells");
    opened
        .grid
        .view
        .scroll_to(3, gtk4::ListScrollFlags::FOCUS, None);
    assert!(settle(|| opened.grid.focused_position() == Some(3)));
    assert!(opened.grid.leave_cells());
    assert!(opened.grid.focused_position().is_none());
}

#[test]
#[ignore = "requires GTK on a private display"]
fn typing_on_a_cell_continues_in_the_search_field() {
    let opened = Opened::new(AppearanceIcon::all());
    assert!(opened.grid.enter_cells());
    assert!(settle(|| opened.grid.focused_position() == Some(0)));
    // What the field's key capture does with a key typed on a cell.
    opened.grid.search.set_text("a");
    assert!(settle(|| opened.grid.search_edited()));
    assert_eq!(opened.grid.search.position(), 1);
    assert!(opened.grid.focused_position().is_none());
}
