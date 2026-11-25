use std::time::{Duration, Instant};

use gtk4::{glib, prelude::*, subclass::prelude::*};
use mimux_gui::window_shell::{host_monogram::HostMonograms, row::TabRowEntry};
use mimux_models::{ProjectAppearance, ProjectColor, rgb_color::RgbColor};

use crate::{
    dev_tab_menu,
    invocation::DevTabMenuScene,
    motion::FrameTime,
    overlay_layer::{OverlayLayer, PanelSide},
    tab_row::TabRow,
};

/// Bounds each wait on the main loop.
const WAIT_MAX: Duration = Duration::from_secs(5);

/// Runs the main loop until `done`, or for at most [`WAIT_MAX`]; returns whether `done`.
fn run_until(done: impl Fn() -> bool) -> bool {
    let context = glib::MainContext::default();
    let deadline = Instant::now() + WAIT_MAX;
    while !done() {
        if Instant::now() >= deadline {
            return false;
        }
        if !context.iteration(false) {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    true
}

/// `entries` with the tab at `shown` shown.
fn showing(entries: &[TabRowEntry], shown: usize) -> Vec<TabRowEntry> {
    entries
        .iter()
        .enumerate()
        .map(|(index, entry)| TabRowEntry {
            selected: index == shown,
            ..entry.clone()
        })
        .collect()
}

#[test]
#[ignore = "requires GTK on a private display"]
fn the_shown_tabs_glow_climbs_in_dims_in_the_background_and_rests_without_ticking() {
    gtk4::init().unwrap();
    let settings = gtk4::Settings::default().unwrap();
    settings.set_gtk_enable_animations(true);
    let invented = dev_tab_menu::invented_row(DevTabMenuScene::Live).unwrap();
    let entries = invented.entries;
    let row = TabRow::new(&OverlayLayer::new(), PanelSide::Below, invented.hooks);
    let window = gtk4::Window::builder()
        .child(row.widget())
        .default_width(900)
        .build();
    row.show(&showing(&entries, 0), &HostMonograms::default());
    window.present();
    let strip = &row.strip;
    // The window's activity sets the strip's backdrop state, which the test sets itself below.
    assert!(run_until(|| strip.is_mapped() && window.is_active()));
    let glows = || strip.imp().glows.borrow();
    let ticking = || strip.imp().tick.borrow().is_some();
    let level = |index: usize| glows().level(&entries[index].key, FrameTime::now(strip));
    // The row's first tabs show at once, and so does their glow.
    assert_eq!(level(0), Some(1.0));
    assert!(run_until(|| !ticking()));

    row.show(&showing(&entries, 1), &HostMonograms::default());
    assert_eq!(level(1), Some(0.0));
    assert!(ticking());
    assert!(run_until(
        || level(1).is_some_and(|level| level > 0.0 && level < 1.0)
    ));
    assert!(run_until(|| !ticking()));
    assert_eq!((level(0), level(1)), (None, Some(1.0)));

    let window_level = || glows().window_level(FrameTime::now(strip));
    strip.set_state_flags(gtk4::StateFlags::BACKDROP, false);
    assert!(ticking());
    assert!(run_until(|| !ticking()));
    assert!(window_level().abs() < f64::EPSILON);
    strip.unset_state_flags(gtk4::StateFlags::BACKDROP);
    assert!(run_until(|| !ticking()));
    assert!((window_level() - 1.0).abs() < f64::EPSILON);

    settings.set_gtk_enable_animations(false);
    row.show(&showing(&entries, 2), &HostMonograms::default());
    assert_eq!((level(1), level(2)), (None, Some(1.0)));
    assert!(!ticking());
    window.destroy();
}

#[test]
#[ignore = "requires GTK on a private display"]
fn an_open_tabs_underline_follows_its_projects_color() {
    gtk4::init().unwrap();
    let invented = dev_tab_menu::invented_row(DevTabMenuScene::Live).unwrap();
    let mut entries = invented.entries;
    let row = TabRow::new(&OverlayLayer::new(), PanelSide::Below, invented.hooks);
    let window = gtk4::Window::builder()
        .child(row.widget())
        .default_width(900)
        .build();
    row.show(&entries, &HostMonograms::default());
    window.present();
    let strip = &row.strip;
    let first_color = || {
        strip
            .imp()
            .underlines
            .borrow()
            .first()
            .map(|drawn| drawn.rgb)
    };
    assert!(run_until(|| first_color().is_some()));

    let violet = ProjectColor::from_rgb(0x9a, 0x7b, 0xe8);
    let recolored = entries[0].project.as_ref().unwrap().id.clone();
    for project in entries
        .iter_mut()
        .filter_map(|entry| entry.project.as_mut())
    {
        if project.id == recolored {
            let icon = project.appearance.icon().clone();
            project.appearance = ProjectAppearance::with_color_override(icon, violet);
        }
    }
    row.show(&entries, &HostMonograms::default());
    assert!(run_until(
        || first_color() == Some(RgbColor::from(violet).components())
    ));
    window.destroy();
}
