//! The process root on Android, where Slint's backend runs `android_main` once the activity
//! starts.

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::{Duration, Instant},
};

use mimux_application::wake_on_lan::send_wake_packet::{self, SendWakePacket};
use mimux_wake_on_lan::UdpWakePacketSender;
use slint::{
    ComponentHandle as _,
    android::android_activity::{MainEvent, PollEvent},
};

use crate::{
    AppWindow, ComputerList, ComputerListFile, ComputerName, ComputerTracker, FIRST_FRAME_LOG_LINE,
    HomeState, LOG_TAG, Language, PROBE_PORT, PROBE_TIMEOUT, Reach, Theme, ThemeSetting,
    ThemeSettingFile, WakeDecision, probe, read_phone_networks,
};

/// How often the home screen takes in looks' results and moves wakes' progress on.
const HOME_TICK: Duration = Duration::from_secs(1);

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
    let list_file = app
        .external_data_path()
        .map(|directory| ComputerListFile::in_directory(&directory));
    let home_slot: Rc<RefCell<Option<Rc<HomeScreen>>>> = Rc::default();
    let listener_slot = home_slot.clone();
    slint::android::init_with_event_listener(app, move |event| {
        let PollEvent::Main(event) = event else {
            return;
        };
        let Some(home) = listener_slot.borrow().clone() else {
            return;
        };
        match event {
            MainEvent::Resume { .. } => home.resume(),
            MainEvent::Pause => home.pause(),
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
    if list_file.is_none() {
        log::warn!("the app has no external files directory, so it reads no computer list");
    }
    let home = HomeScreen::start(&window, list_file);
    *home_slot.borrow_mut() = Some(home.clone());
    home.resume();
    report_first_frame(&window);
    window.run()?;
    Ok(())
}

/// What the probe and wake threads tell the home screen.
enum HomeEvent {
    Probed {
        name: ComputerName,
        reach: Reach,
        at: Instant,
    },
    WakeNotSent {
        name: ComputerName,
    },
}

/// The home screen's shell: it reads the computer list and the phone's networks, runs the looks and
/// sends the wakes the tracker decides on, and shows what the tracker holds.
struct HomeScreen {
    window: slint::Weak<AppWindow>,
    list_file: Option<ComputerListFile>,
    tracker: RefCell<ComputerTracker>,
    shown: RefCell<Option<HomeState>>,
    logged_summary: RefCell<String>,
    networks_readable: Cell<Option<bool>>,
    events: Receiver<HomeEvent>,
    event_sender: Sender<HomeEvent>,
    timer: slint::Timer,
}

impl HomeScreen {
    fn start(window: &AppWindow, list_file: Option<ComputerListFile>) -> Rc<Self> {
        let (event_sender, events) = mpsc::channel();
        let home = Rc::new(Self {
            window: window.as_weak(),
            list_file,
            tracker: RefCell::default(),
            shown: RefCell::default(),
            logged_summary: RefCell::default(),
            networks_readable: Cell::default(),
            events,
            event_sender,
            timer: slint::Timer::default(),
        });
        HomeState::default().show(window);
        let weak = Rc::downgrade(&home);
        window.on_wake_requested(move |name| {
            if let (Some(home), Some(name)) = (weak.upgrade(), ComputerName::new(&name)) {
                home.wake(&name);
            }
        });
        home
    }

    /// Reads the list again and looks for every computer, as the app comes to the front.
    fn resume(self: &Rc<Self>) {
        self.load_list();
        self.tracker.borrow_mut().look_again();
        self.tick();
        let weak: Weak<Self> = Rc::downgrade(self);
        self.timer
            .start(slint::TimerMode::Repeated, HOME_TICK, move || {
                if let Some(home) = weak.upgrade() {
                    home.tick();
                }
            });
    }

    fn pause(&self) {
        self.timer.stop();
    }

    fn load_list(&self) {
        let Some(list_file) = &self.list_file else {
            return;
        };
        let list = match list_file.load() {
            Ok(Some(list)) => {
                log::info!(
                    "{} computers in {}",
                    list.computers().len(),
                    list_file.path().display()
                );
                list
            }
            Ok(None) => {
                log::info!("no computer list at {}", list_file.path().display());
                ComputerList::default()
            }
            Err(error) => {
                log::warn!(
                    "{} holds no usable computer list: {error}",
                    list_file.path().display()
                );
                ComputerList::default()
            }
        };
        self.tracker.borrow_mut().follow(&list);
    }

    fn read_networks(&self) {
        let networks = read_phone_networks();
        let readable = networks.is_ok();
        if self.networks_readable.replace(Some(readable)) != Some(readable) {
            match &networks {
                Ok(networks) => log::info!("the phone's networks: {networks:?}"),
                Err(error) => log::warn!("the app cannot tell which network it is on: {error}"),
            }
        }
        self.tracker
            .borrow_mut()
            .read_networks(networks.as_deref().ok());
    }

    fn tick(&self) {
        let now = Instant::now();
        {
            let mut tracker = self.tracker.borrow_mut();
            while let Ok(event) = self.events.try_recv() {
                match event {
                    HomeEvent::Probed { name, reach, at } => tracker.probed(&name, reach, at),
                    HomeEvent::WakeNotSent { name } => tracker.wake_not_sent(&name),
                }
            }
            tracker.tick(now);
        }
        self.read_networks();
        let due = self.tracker.borrow_mut().probes_due(now);
        for request in due {
            let sender = self.event_sender.clone();
            thread::spawn(move || {
                let reach = probe(&request.addresses, PROBE_PORT, PROBE_TIMEOUT);
                // The receiver has gone only once the app stops.
                let _ = sender.send(HomeEvent::Probed {
                    name: request.name,
                    reach,
                    at: Instant::now(),
                });
            });
        }
        self.show();
    }

    fn wake(&self, name: &ComputerName) {
        self.read_networks();
        let decision = self.tracker.borrow_mut().request_wake(name, Instant::now());
        match decision {
            WakeDecision::Send(command) => {
                log::info!(
                    "waking {}: sending to {} from {}",
                    name.as_str(),
                    command.route.destination,
                    command.route.local_address
                );
                let sender = self.event_sender.clone();
                let name = name.clone();
                thread::spawn(move || send_wake(&name, command, &sender));
            }
            WakeDecision::Refused => {
                log::info!(
                    "not waking {}: the phone is not on its home network",
                    name.as_str()
                );
            }
            WakeDecision::Ignored => {}
        }
        self.show();
    }

    fn show(&self) {
        let Some(window) = self.window.upgrade() else {
            return;
        };
        let state = self.tracker.borrow().home_state();
        let mut shown = self.shown.borrow_mut();
        if shown.as_ref() != Some(&state) {
            let summary = state.summary();
            if *self.logged_summary.borrow() != summary {
                log::info!("home screen: {summary}");
                *self.logged_summary.borrow_mut() = summary;
            }
            state.show(&window);
            *shown = Some(state);
        }
    }
}

/// Sends a wake's packets, telling the home screen when they did not go out.
fn send_wake(name: &ComputerName, command: SendWakePacket, home: &Sender<HomeEvent>) {
    if let Err(error) = send_wake_packet::execute(command, &UdpWakePacketSender) {
        log::warn!(
            "the wake for {} did not go out: {}",
            name.as_str(),
            error_chain(&error)
        );
        // The receiver has gone only once the app stops.
        let _ = home.send(HomeEvent::WakeNotSent { name: name.clone() });
    }
}

/// An error and its causes, outermost first, on one line.
fn error_chain(error: &dyn std::error::Error) -> String {
    std::iter::successors(Some(error), |error| error.source())
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(": ")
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
