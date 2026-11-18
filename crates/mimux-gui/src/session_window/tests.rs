use std::time::{Duration, Instant};

use super::*;
use crate::{application::expected_content_scale, side_panel_view::SlotPanel};

/// Bounds the wait for the test window to lay out.
const SETTLE_DURATION_MAX: Duration = Duration::from_secs(5);
/// The Agents column's width, well under the window's.
const COLUMN_WIDTH_PX: u32 = 300;

/// Runs the main loop until `done`, for at most [`SETTLE_DURATION_MAX`].
fn settle(done: impl Fn() -> bool) {
    let context = glib::MainContext::default();
    let deadline = Instant::now() + SETTLE_DURATION_MAX;
    while !done() && Instant::now() < deadline {
        if !context.iteration(false) {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

#[test]
#[ignore = "requires GTK on a private display"]
fn the_session_windows_agents_column_keeps_its_width_below_the_top_bar() {
    libadwaita::init().unwrap();
    let application = libadwaita::Application::builder()
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    application.register(gio::Cancellable::NONE).unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let directory = tempfile::tempdir().unwrap();
    let config = ConfigSource::File(directory.path().join("config"))
        .load(expected_content_scale())
        .unwrap()
        .config;
    let preview = ChromePreview::new(
        &application,
        config,
        COLUMN_WIDTH_PX,
        runtime.handle().clone(),
    );
    let agents = preview.chrome.features.agents.as_ref().unwrap();
    let window = preview.window();
    window.set_default_size(1200, 700);
    window.present();
    agents.column.show(true);
    let sidebar = SlotPanel::widget(&*agents.sidebar);
    let top = || {
        sidebar
            .compute_bounds(window)
            .map_or(0.0, |bounds| f64::from(bounds.y()))
    };
    let band = || f64::from(preview.chrome.frame.top_bar_height());
    settle(|| sidebar.is_mapped() && window.width() > 1000 && band() > 0.0 && top() >= band());
    assert_eq!(
        sidebar.width().unsigned_abs(),
        COLUMN_WIDTH_PX,
        "the sidebar in a window {} wide",
        window.width()
    );
    assert!(
        band() > 0.0 && top() >= band(),
        "the sidebar starts {} below the window's top, under a top bar {} high",
        top(),
        band()
    );
}
