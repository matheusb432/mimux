//! The process roots on Android: Slint's backend runs `android_main` once the activity starts, and
//! the relay's foreground service calls `startRelay` as it starts, at boot or when the app opens.
//! Both share one watch of the computers in the process.

mod scanner;
mod updater;

use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::{Rc, Weak},
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use jni::{
    EnvUnowned,
    errors::ThrowRuntimeExAndDefault,
    objects::{JClass, JString},
};
use mimux_models::phone_computer_list::PhoneComputerName;
use slint::{
    ComponentHandle as _,
    android::android_activity::{AndroidAppWaker, MainEvent, PollEvent},
};
use updater::UPDATE;

use crate::{
    AppWindow, BootInstant, ComputerListFile, ComputerWatch, FIRST_FRAME_LOG_LINE, HomeState,
    LOG_TAG, Language, PhonePorts, Relay, RelaySettings, RelayStatus, Theme, ThemeSetting,
    ThemeSettingFile, UpdateStatus,
};

/// How often the home screen shows what the watch and the relay are doing.
const HOME_TICK: Duration = Duration::from_secs(1);

/// The process's watch of its computers, which the home screen and the relay share.
static WATCH: OnceLock<ComputerWatch> = OnceLock::new();
/// The relay, once the service started it, or `None` when it could not start.
static RELAY: OnceLock<Option<Relay>> = OnceLock::new();

fn init_logging() {
    android_logger::init_once(
        android_logger::Config::default()
            .with_tag(LOG_TAG)
            .with_max_level(log::LevelFilter::Info)
            .with_filter(
                android_logger::FilterBuilder::new()
                    .filter_level(log::LevelFilter::Info)
                    // wtransport logs a line for each stream a page opens.
                    .filter_module("wtransport", log::LevelFilter::Warn)
                    .build(),
            ),
    );
}

/// The watch, made the first time either root asks, over the list in `list_directory`; the app's
/// external files directory is the same for both.
fn watch(list_directory: Option<&Path>) -> &'static ComputerWatch {
    WATCH.get_or_init(|| {
        if list_directory.is_none() {
            log::warn!("the app has no external files directory, so it reads no computer list");
        }
        ComputerWatch::new(
            PhonePorts,
            list_directory.map(ComputerListFile::in_directory),
        )
    })
}

fn relay_status() -> RelayStatus {
    match RELAY.get() {
        None => RelayStatus::Starting,
        Some(None) => RelayStatus::Stopped,
        Some(Some(relay)) => relay.status(),
    }
}

/// Called by `RelayService.onCreate` with the app's external files directory, or null without one,
/// and its internal files directory, where the relay keeps its certificates.
#[unsafe(no_mangle)]
pub extern "system" fn Java_com_mimux_android_RelayService_startRelay<'caller>(
    mut unowned_env: EnvUnowned<'caller>,
    _class: JClass<'caller>,
    list_directory: JString<'caller>,
    internal_directory: JString<'caller>,
) {
    init_logging();
    let outcome = unowned_env.with_env(|_env| -> Result<(), jni::errors::Error> {
        let list_directory =
            (!list_directory.is_null()).then(|| PathBuf::from(list_directory.to_string()));
        let internal_directory =
            (!internal_directory.is_null()).then(|| PathBuf::from(internal_directory.to_string()));
        let watch = watch(list_directory.as_deref()).clone();
        let settings = RelaySettings::on_tailnet(internal_directory.as_deref());
        RELAY.get_or_init(|| match Relay::start(watch, settings) {
            Ok(relay) => {
                log::info!("the wake relay started");
                Some(relay)
            }
            Err(error) => {
                log::error!("the wake relay could not start: {error}");
                None
            }
        });
        Ok(())
    });
    outcome.resolve::<ThrowRuntimeExAndDefault>();
}

// android-activity declares this function with Rust's ABI and calls it on the app's main thread.
#[unsafe(no_mangle)]
extern "Rust" fn android_main(app: slint::android::AndroidApp) {
    init_logging();
    if let Err(error) = run(app) {
        log::error!("the app stopped: {error}");
    }
}

fn run(app: slint::android::AndroidApp) -> Result<(), Box<dyn std::error::Error>> {
    let language = Language::from_device_language(app.config().language().as_deref());
    let theme_file = app
        .internal_data_path()
        .map(|directory| ThemeSettingFile::in_directory(&directory));
    let watch = watch(app.external_data_path().as_deref()).clone();
    let scanner_app = app.clone();
    let waker = app.create_waker();
    let home_slot: Rc<RefCell<Option<Rc<HomeScreen>>>> = Rc::default();
    let listener_slot = home_slot.clone();
    slint::android::init_with_event_listener(app, move |event| {
        let Some(home) = listener_slot.borrow().clone() else {
            return;
        };
        match event {
            PollEvent::Main(MainEvent::Resume { .. }) => home.resume(),
            PollEvent::Main(MainEvent::Pause) => home.pause(),
            PollEvent::Wake
                if home.changed.swap(false, Ordering::Relaxed) && home.timer.running() =>
            {
                let status = UPDATE
                    .get()
                    .map_or_else(UpdateStatus::default, crate::update::AppUpdate::status);
                home.show((home.watch.snapshot(), relay_status(), status));
            }
            _ => {}
        }
    })?;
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
    let home = HomeScreen::start(&window, watch, waker);
    let file = scanner_app
        .external_data_path()
        .as_deref()
        .map(ComputerListFile::in_directory);
    let weak_home = Rc::downgrade(&home);
    ComputerListFile::connect_editor(&window, file, move || {
        if let Some(home) = weak_home.upgrade() {
            home.watch.look_again();
            home.tick(false);
        }
    });
    let weak = window.as_weak();
    window.on_scan_requested(move || {
        let weak = weak.clone();
        scanner::scan(&scanner_app, move |result| {
            let Some(window) = weak.upgrade() else { return };
            match result {
                Ok(Some(text)) => window.invoke_scanned(text.into()),
                Ok(None) => {}
                Err(()) => window.set_problem(crate::screens::EditorProblem::Scan),
            }
        });
    });
    *home_slot.borrow_mut() = Some(home.clone());
    home.resume();
    report_first_frame(&window);
    window.run()?;
    Ok(())
}

/// The home screen's shell: it shows what the shared watch and the relay are doing, every
/// [`HOME_TICK`] while the app is in front, and hands the watch each press of Wake.
struct HomeScreen {
    window: slint::Weak<AppWindow>,
    watch: ComputerWatch,
    shown: RefCell<Option<(HomeState, RelayStatus, UpdateStatus)>>,
    timer: slint::Timer,
    waker: AndroidAppWaker,
    changed: Arc<AtomicBool>,
}

impl HomeScreen {
    fn start(window: &AppWindow, watch: ComputerWatch, waker: AndroidAppWaker) -> Rc<Self> {
        let home = Rc::new(Self {
            window: window.as_weak(),
            watch,
            shown: RefCell::default(),
            timer: slint::Timer::default(),
            waker,
            changed: Arc::default(),
        });
        HomeState::default().show(window);
        relay_status().show(window);
        let weak = Rc::downgrade(&home);
        window.on_wake_requested(move |name| {
            if let (Some(home), Some(name)) = (weak.upgrade(), PhoneComputerName::new(&name)) {
                home.wake(&name);
            }
        });
        window.on_update_requested(|| {
            if let Some(update) = UPDATE.get() {
                update.install();
            }
        });
        home
    }

    /// Reads the list again and looks for every computer, as the app comes to the front.
    fn resume(self: &Rc<Self>) {
        if self.timer.running() {
            return;
        }
        let waker = self.waker.clone();
        let changed = self.changed.clone();
        self.watch.set_on_change(Some(Box::new(move || {
            changed.store(true, Ordering::Relaxed);
            waker.wake();
        })));
        self.watch.look_again();
        self.tick(true);
        let weak: Weak<Self> = Rc::downgrade(self);
        self.timer
            .start(slint::TimerMode::Repeated, HOME_TICK, move || {
                if let Some(home) = weak.upgrade() {
                    home.tick(false);
                }
            });
    }

    fn pause(&self) {
        self.timer.stop();
        self.watch.set_on_change(None);
    }

    fn tick(&self, came_to_front: bool) {
        let now = BootInstant::now();
        let home = self.watch.read(now);
        let status = UPDATE.get().map_or_else(UpdateStatus::default, |update| {
            update.check_if_due(
                now,
                came_to_front,
                self.watch.page_origins().unwrap_or_default(),
            );
            update.status()
        });
        self.show((home, relay_status(), status));
    }

    fn wake(&self, name: &PhoneComputerName) {
        // The card shows what came of it on the next read, and the watch logs a refusal.
        let _ = self.watch.request_wake(name, BootInstant::now());
        self.tick(false);
    }

    fn show(&self, state: (HomeState, RelayStatus, UpdateStatus)) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let mut shown = self.shown.borrow_mut();
        if shown.as_ref() == Some(&state) {
            return;
        }
        state.0.show(&window);
        state.1.show(&window);
        state.2.show(&window);
        *shown = Some(state);
    }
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
