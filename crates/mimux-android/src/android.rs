//! The process root on Android, where Slint's backend runs `android_main` once the activity
//! starts.

use std::cell::Cell;

use slint::ComponentHandle as _;

use crate::{
    AppWindow, FIRST_FRAME_LOG_LINE, HomeState, LOG_TAG, Language, Theme, ThemeSetting,
    ThemeSettingFile,
};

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
    let theme_file = app
        .internal_data_path()
        .map(|directory| ThemeSettingFile::in_directory(&directory));
    slint::android::init(app)?;
    let window = AppWindow::new()?;
    if let Err(error) = language.select() {
        log::warn!("showing English instead of {language:?}: {error}");
    }
    match &theme_file {
        Some(theme_file) => keep_theme_setting(&window, theme_file.clone()),
        None => {
            log::warn!("the app has no data directory, so its theme setting lasts until it stops");
        }
    }
    // The phone holds no computers yet, so the home screen says how to add them.
    HomeState::default().show(&window);
    report_first_frame(&window);
    window.run()?;
    Ok(())
}

fn keep_theme_setting(window: &AppWindow, theme_file: ThemeSettingFile) {
    let setting = theme_file.load().unwrap_or_else(|error| {
        log::warn!("following the phone's theme: {error}");
        ThemeSetting::FollowPhone
    });
    window.global::<Theme>().set_setting(setting);
    window.on_theme_chosen(move |setting| {
        if let Err(error) = theme_file.save(setting) {
            log::warn!(
                "cannot keep the theme setting {}: {error}",
                setting.stored_name()
            );
        }
    });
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
