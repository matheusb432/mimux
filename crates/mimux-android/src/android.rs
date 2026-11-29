//! The process root on Android, where Slint's backend runs `android_main` once the activity
//! starts.

use std::cell::Cell;

use slint::ComponentHandle as _;

use crate::{AppWindow, FIRST_FRAME_LOG_LINE, LOG_TAG, Language};

// android-activity declares this function with Rust's ABI and calls it on the app's main thread.
#[unsafe(no_mangle)]
extern "Rust" fn android_main(app: slint::android::AndroidApp) {
    android_logger::init_once(
        android_logger::Config::default()
            .with_tag(LOG_TAG)
            .with_max_level(log::LevelFilter::Info),
    );
    if let Err(error) = run(app) {
        log::error!("the app stopped: {error}");
    }
}

fn run(app: slint::android::AndroidApp) -> Result<(), Box<dyn std::error::Error>> {
    let language = Language::from_device_language(app.config().language().as_deref());
    slint::android::init(app)?;
    let window = AppWindow::new()?;
    if let Err(error) = language.select() {
        log::warn!("showing English instead of {language:?}: {error}");
    }
    report_first_frame(&window);
    window.run()?;
    Ok(())
}

fn report_first_frame(window: &AppWindow) {
    let reported = Cell::new(false);
    let outcome = window.window().set_rendering_notifier(move |state, _| {
        if matches!(state, slint::RenderingState::AfterRendering) && !reported.replace(true) {
            log::info!("{FIRST_FRAME_LOG_LINE}");
        }
    });
    if let Err(error) = outcome {
        log::warn!("cannot report the first frame: {error}");
    }
}
