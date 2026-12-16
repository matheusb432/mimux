//! The desk pet: one X11 window that animates Mimo from the merged reports of every session.
//! `show` and `hide` steer a running pet through a hidden flag; a second pet exits on the lock.

mod bounds;
pub mod cache;
mod chrome;
mod click;
mod control;
mod crowd;
mod drag;
mod fall;
mod flight;
mod gui_launch;
mod hover;
mod launch;
mod menu;
mod monitor;
mod place;
mod restart;
mod saved;
mod scale;
mod startup;
mod usage;
mod waiting;
mod window;

use std::{
    collections::BTreeMap,
    mem,
    ops::ControlFlow,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use bounds::{Bounds, Floor, WalkRange, WalkingArea};
use click::ClickOutcome;
use control::{DeskControl, MonitorWaitNotice};
use crowd::Crowd;
use drag::{Release, ThrowDrag};
use fall::Fall;
use flight::{Flight, FlightBounds, Throw};
use gui_launch::GuiLaunches;
use hover::{HoverCard, Surroundings};
use launch::{
    StartupReport, hidden_flag_path, hide_in, lock_path, report_started, report_startup,
    request_show, take_show_request, take_single_instance_lock, watch_stop_signals,
};
pub use launch::{hide, runtime_directory, show};
use menu::{MenuAction, MenuSettings, MenuStatus};
use mimux_models::{HostSession, connections::ConfiguredServerPort};
use mimux_wire::pet::{DeskSettings, PetLook, Scale};
use monitor::{Monitor, MonitorLayout};
use place::{ScreenRect, WindowPosition, centre, format_position, parse_position};
pub use restart::{restart, running_pet};
use scale::ScaleLayout;
use usage::{
    UsageMonitor,
    widget::{UsageWidget, attachment::PetAnchor},
};
use waiting::WaitingRow;
use window::{
    CardPlace, DeskInput, DeskWindow, DisplayConnectError, MonitorWatch,
    picker::{BoundsPicker, PickerOutcome, Selection, SelectionKind},
};

use crate::{
    FrameSize,
    canvas::Canvas,
    director::CacheAlert,
    paint::DoneBadge,
    report::{CrowdReport, Report, SessionId},
    server_link::{
        ServerLink, ServerReach,
        projects::ProjectCatalog,
        sessions::{self, SessionReports, WaitingSession},
    },
    stage::Stage,
};

/// Mimo takes a new pose this often and holds it between, as sprite animation does; a held
/// pose sends the X server nothing.
const POSE_INTERVAL: Duration = Duration::from_millis(100);
/// A thrown or dropped Mimo's window moves this often, smoother than his poses change.
const FLIGHT_MOVE_INTERVAL: Duration = Duration::from_nanos(16_666_667);
const DRAG_MOVE_INTERVAL: Duration = Duration::from_nanos(4_166_667);
const LOG_FILE_NAME: &str = "desk.log";
const HIDDEN_CHECK_INTERVAL: Duration = Duration::from_millis(250);
/// While no monitor is on, Mimo reads them again this often, for a server that reports no
/// change, as one without `RandR`, and for a stop signal that lands between two waits.
const MONITOR_WAKE_CHECK_INTERVAL: Duration = Duration::from_secs(1);

/// Runs the pet in the foreground until it is stopped.
pub fn desk(size: FrameSize, mut notify_ready: bool) -> anyhow::Result<()> {
    let process_id = std::process::id();
    let is_stopping = watch_stop_signals()?;
    let runtime_directory = runtime_directory()?;
    // XWayland can leave its first mapped window invisible; remap after setup.
    request_show(&runtime_directory)?;
    let Some(_lock_file) = take_single_instance_lock(&lock_path(&runtime_directory))? else {
        if notify_ready {
            report_startup(StartupReport::Shown);
        }
        return Ok(());
    };
    let Some(layout) = wait_for_monitor(&runtime_directory, &is_stopping, &mut notify_ready)?
    else {
        return Ok(());
    };

    let mut control = DeskControl::open(&runtime_directory);
    let (mut desk_window, mut usage_widget, mut interaction) = open_windows(size, &layout)?;

    let mut stage = Stage::new(desk_window.layout(), seed(process_id));
    stage.set_look(interaction.look);
    let mut usage = UsageMonitor::start();
    let mut sessions = Sessions::new(&runtime_directory)?;
    let mut is_hidden = false;
    let mut animation = Animation::new(desk_window.size_base(), Instant::now());
    let mut next_hidden_check = Instant::now();
    while !is_stopping.load(Ordering::Relaxed) {
        sessions.follow_server();
        usage.poll(sessions.usage(), sessions.is_server_lost());
        sessions.reap_launches(&desk_window);
        let pet_control = interaction.poll(
            &mut desk_window,
            &mut usage_widget,
            &mut stage,
            &mut control,
            (&mut sessions, &usage),
            !is_hidden,
        )?;
        if !matches!(pet_control, PetControl::Continue) {
            next_hidden_check = Instant::now();
        }
        if pet_control.apply(&runtime_directory).is_break() {
            return Ok(());
        }

        if Instant::now() >= next_hidden_check {
            next_hidden_check = Instant::now() + HIDDEN_CHECK_INTERVAL;
            is_hidden = follow_visibility_requests(
                &runtime_directory,
                is_hidden,
                (&mut desk_window, &mut usage_widget, &mut stage),
                &mut interaction,
            )?;
        }

        if is_hidden {
            interaction.cancel_drag(&mut desk_window, &mut stage)?;
        }
        usage_widget.follow_saved_accounts();

        animation.advance(
            Instant::now(),
            is_hidden,
            &mut desk_window,
            (&mut stage, &mut sessions),
            &mut interaction,
        )?;

        let anchor = (!is_hidden).then(|| interaction.pet_anchor(&desk_window, &stage));
        usage_widget.present(&usage, anchor.as_ref())?;
        control.publish(interaction.desk_settings(&usage_widget, !is_hidden));

        if notify_ready {
            report_started(&desk_window, is_hidden)?;
            notify_ready = false;
        }

        let timeout = interaction.next_input_wait(
            (!is_hidden).then(|| animation.next_wake(&interaction.motion)),
            next_hidden_check,
            usage_widget.is_dragging(),
        );
        usage_widget.wait_for_input(&mut desk_window, interaction.picker.as_mut(), timeout)?;
    }
    Ok(())
}

/// The monitors, once one is on. While none is, as while every display sleeps, Mimo tells his
/// launch so and waits, holding the single-instance lock, until one wakes or he is stopped, which
/// returns `None`. A display no graphical session serves is reported to the launch as such.
fn wait_for_monitor(
    runtime_directory: &Path,
    is_stopping: &AtomicBool,
    notify_ready: &mut bool,
) -> anyhow::Result<Option<MonitorLayout>> {
    let watch = MonitorWatch::connect().inspect_err(|error| {
        if *notify_ready && matches!(error, DisplayConnectError::NoSession(_)) {
            report_startup(StartupReport::NoSession);
        }
    })?;
    if let Some(layout) = watch.monitor_layout_if_on()? {
        return Ok(Some(layout));
    }
    eprintln!("no monitor is on, so Mimo waits for one to wake");
    let _notice = MonitorWaitNotice::publish(runtime_directory)
        .inspect_err(|error| {
            eprintln!("the GUI settings picker cannot tell that Mimo waits: {error}");
        })
        .ok();
    if mem::take(notify_ready) {
        report_startup(StartupReport::WaitingForMonitor);
    }
    if let Err(error) = watch.watch_monitors() {
        eprintln!(
            "Mimo checks for a monitor every {} ms instead of watching them: {error:#}",
            MONITOR_WAKE_CHECK_INTERVAL.as_millis()
        );
    }
    while !is_stopping.load(Ordering::Relaxed) {
        watch.wait_for_change(MONITOR_WAKE_CHECK_INTERVAL)?;
        if let Some(layout) = watch.monitor_layout_if_on()? {
            return Ok(Some(layout));
        }
    }
    Ok(None)
}

/// Carries out the `show` and `hide` the command line and the menus requested, and reports whether
/// Mimo is hidden now.
fn follow_visibility_requests(
    runtime_directory: &Path,
    is_hidden: bool,
    (desk_window, usage_widget, stage): (&mut DeskWindow, &mut UsageWidget, &mut Stage),
    interaction: &mut Interaction,
) -> anyhow::Result<bool> {
    let should_hide = hidden_flag_path(runtime_directory).exists();
    let show_requested = take_show_request(runtime_directory)?;
    if !show_requested && should_hide == is_hidden {
        return Ok(is_hidden);
    }
    if !should_hide {
        interaction.fit_on_screen(desk_window, stage)?;
        usage_widget.fit_on_screen()?;
    }
    set_visible(desk_window, !should_hide)?;
    interaction.is_present_forced |= !should_hide;
    Ok(should_hide)
}

/// Mimo's poses as the window shows them: the canvas each is painted on, the frame the window
/// holds, and when the next pose and the next move of a flight are due.
struct Animation {
    canvas: Canvas,
    last_presented: Canvas,
    pose_clock: PoseClock,
    next_flight_move: Instant,
}

impl Animation {
    fn new(size: FrameSize, now: Instant) -> Self {
        Self {
            canvas: canvas_for(size),
            last_presented: canvas_for(size),
            pose_clock: PoseClock::new(now),
            next_flight_move: now,
        }
    }

    fn next_wake(&self, motion: &Motion) -> Instant {
        match motion {
            Motion::Flying(_) => self.pose_clock.next.min(self.next_flight_move),
            Motion::Resting | Motion::Held(_) => self.pose_clock.next,
        }
    }

    /// Takes the pose and the flight move due at `now`, and sends the window what changed: a
    /// frame when his pixels differ from the ones it shows, a move while he only flies on, and
    /// nothing while he holds a pose in place or is hidden.
    fn advance(
        &mut self,
        now: Instant,
        is_hidden: bool,
        window: &mut DeskWindow,
        (stage, sessions): (&mut Stage, &mut Sessions),
        interaction: &mut Interaction,
    ) -> anyhow::Result<()> {
        if resize_canvases(
            window.size_base(),
            &mut self.canvas,
            &mut self.last_presented,
        ) {
            self.pose_clock.next = now;
        }
        let was_flying = matches!(interaction.motion, Motion::Flying(_));
        let mut pose_delta = self.pose_clock.take_due(now);
        if is_hidden {
            return Ok(());
        }
        if mem::take(&mut interaction.is_look_changed) && pose_delta.is_none() {
            pose_delta = Some(self.pose_clock.take_now(now));
        }
        let mut is_landing = false;
        if pose_delta.is_some() || (was_flying && now >= self.next_flight_move) {
            is_landing = interaction.advance_flight(window, stage, now);
            self.next_flight_move = now + FLIGHT_MOVE_INTERVAL;
            if is_landing && pose_delta.is_none() {
                // Landing puts him elsewhere on his stage, which the frame that lands him shows.
                pose_delta = Some(self.pose_clock.take_now(now));
            }
        }
        let is_changed = pose_delta.is_some_and(|delta| self.take_pose(stage, sessions, delta));
        if !(is_changed || is_landing || interaction.is_present_forced) {
            if was_flying {
                window.move_to(interaction.position)?;
            }
            return Ok(());
        }
        if pose_delta.is_some() {
            std::mem::swap(&mut self.canvas, &mut self.last_presented);
        }
        window.present_at(&self.last_presented, interaction.position, is_landing)?;
        interaction.is_present_forced = false;
        Ok(())
    }

    /// Advances Mimo by `delta`, paints his pose, and reports whether it differs from the frame
    /// the window shows.
    fn take_pose(&mut self, stage: &mut Stage, sessions: &mut Sessions, delta: Duration) -> bool {
        let cache_alert = sessions.cache_alert(SystemTime::now());
        stage.advance(&sessions.hear(), cache_alert, delta.as_secs_f32());
        self.canvas.clear();
        stage.paint_into(
            &mut self.canvas,
            sessions.done_badge(),
            sessions.is_server_lost(),
        );
        self.last_presented.bytes() != self.canvas.bytes()
    }
}

/// When Mimo takes his poses: on a grid of `POSE_INTERVAL`, skipping the ones a stall missed.
struct PoseClock {
    last: Instant,
    next: Instant,
}

impl PoseClock {
    fn new(now: Instant) -> Self {
        Self {
            last: now,
            next: now,
        }
    }

    /// Takes the pose due at `now` and gives the time since the last one, or `None` before the
    /// next is due.
    fn take_due(&mut self, now: Instant) -> Option<Duration> {
        if now < self.next {
            return None;
        }
        let delta = now.saturating_duration_since(self.last);
        self.last = now;
        self.next += POSE_INTERVAL;
        if self.next <= now {
            self.next = now + POSE_INTERVAL;
        }
        Some(delta)
    }

    /// Takes a pose at `now`, off the grid, which starts again from it.
    fn take_now(&mut self, now: Instant) -> Duration {
        let delta = now.saturating_duration_since(self.last);
        self.last = now;
        self.next = now + POSE_INTERVAL;
        delta
    }
}

fn resize_canvases(size: FrameSize, canvas: &mut Canvas, last_presented: &mut Canvas) -> bool {
    let (width, height) = (usize::from(size.width_px), usize::from(size.height_px));
    if (canvas.width_px(), canvas.height_px()) == (width, height) {
        return false;
    }
    *canvas = canvas_for(size);
    *last_presented = canvas_for(size);
    true
}

fn canvas_for(size: FrameSize) -> Canvas {
    Canvas::new(usize::from(size.width_px), usize::from(size.height_px))
}

enum PetControl {
    Continue,
    Show,
    /// The picker chooses bounds for Mimo, so a hidden pet shows; a shown one is left as he is.
    ShowForPicker,
    Hide,
    Quit,
}

impl PetControl {
    fn apply(self, runtime_directory: &Path) -> ControlFlow<()> {
        let result = match self {
            Self::Continue => return ControlFlow::Continue(()),
            Self::Quit => return ControlFlow::Break(()),
            Self::Show | Self::ShowForPicker => request_show(runtime_directory),
            Self::Hide => hide_in(runtime_directory),
        };
        if let Err(error) = result {
            eprintln!("could not change Mimo's visibility: {error:#}");
        }
        ControlFlow::Continue(())
    }
}

/// Every agent the server reports, here and on its hosts, their merge the stage animates, the
/// sessions waiting on the user and the projects that name them, the sessions done since the user
/// last looked, and the mimux-gui launches opening them.
struct Sessions {
    link: ServerLink,
    generation_seen: Option<u64>,
    mapper: SessionReports,
    reports: BTreeMap<SessionId, Report>,
    waiting: Vec<WaitingSession>,
    projects: ProjectCatalog,
    port: Option<ConfiguredServerPort>,
    reach: ServerReach,
    usage: Option<mimux_models::claude_usage::ClaudeUsageSnapshot>,
    crowd: Crowd,
    gui_launches: GuiLaunches,
}

impl Sessions {
    fn new(runtime_directory: &Path) -> anyhow::Result<Self> {
        Ok(Self {
            link: ServerLink::start()?,
            generation_seen: None,
            mapper: SessionReports::default(),
            reports: BTreeMap::new(),
            waiting: Vec::new(),
            projects: ProjectCatalog::default(),
            port: None,
            reach: ServerReach::Connecting,
            usage: None,
            crowd: Crowd::new(),
            gui_launches: GuiLaunches::new(runtime_directory.join(LOG_FILE_NAME)),
        })
    }

    /// Takes what the link learned since the last call. A lost server leaves no agents or usage,
    /// so Mimo idles.
    fn follow_server(&mut self) {
        let generation = self.link.generation();
        if self.generation_seen == Some(generation) {
            return;
        }
        self.generation_seen = Some(generation);
        let state = self.link.state();
        if std::mem::discriminant(&self.reach) != std::mem::discriminant(&state.reach) {
            match &state.reach {
                ServerReach::Lost(lost) => eprintln!("lost Mimux's server: {}", lost.cause),
                ServerReach::Reached => eprintln!("reached Mimux's server"),
                ServerReach::Connecting => {}
            }
        }
        self.reports = self.mapper.reports(&state.agents);
        self.waiting = sessions::waiting_sessions(&state.agents);
        self.projects = state.projects;
        self.port = state.port;
        self.reach = state.reach;
        self.usage = state.usage;
    }

    fn is_server_lost(&self) -> bool {
        matches!(self.reach, ServerReach::Lost(_))
    }

    fn usage(&self) -> Option<&mimux_models::claude_usage::ClaudeUsageSnapshot> {
        self.usage.as_ref()
    }

    /// The merged report the stage animates.
    fn hear(&mut self) -> CrowdReport {
        self.crowd.hear(&self.reports, Instant::now())
    }

    fn reports(&self) -> &BTreeMap<SessionId, Report> {
        &self.reports
    }

    fn reap_launches(&mut self, window: &DeskWindow) {
        self.gui_launches.reap(window);
    }

    /// What the card and the menu show for the sessions waiting on the user.
    fn waiting_rows(&self) -> Vec<WaitingRow> {
        waiting::waiting_rows(&self.waiting, &self.projects)
    }

    /// Opens `session` in mimux-gui for the server Mimo follows, the window it opens answering
    /// the user input at `time_ms`, and reports whether the launch began.
    fn open_in_gui(
        &mut self,
        window: &DeskWindow,
        session: &HostSession,
        time_ms: Option<u32>,
    ) -> bool {
        let Some(port) = self.port else {
            eprintln!(
                "not opening session {} in mimux-gui: Mimo has not reached Mimux's server",
                session.key()
            );
            return false;
        };
        self.gui_launches.open(
            &gui_launch::GuiTarget::Session(session.clone()),
            Some(port),
            time_ms,
            window,
        )
    }

    fn cache_alert(&self, now: SystemTime) -> CacheAlert {
        cache::cache_alert(self.reports(), now)
    }

    fn done_badge(&self) -> Option<DoneBadge> {
        DoneBadge::new(self.crowd.done_session_count())
    }

    /// What the menu's status strip says about these sessions and the accounts `usage` tracks.
    fn menu_status(&self, usage: &UsageMonitor) -> MenuStatus {
        MenuStatus::new(
            self.waiting_rows(),
            self.crowd.done_session_count(),
            &usage.view(SystemTime::now()),
        )
    }

    fn open_relevant(&mut self, window: &DeskWindow, time_ms: Option<u32>) {
        let outcome = click::click_outcome(
            &self.waiting,
            &click::done_sessions(&self.crowd.done_session_ids(), &self.reports),
            &self.reports,
            SystemTime::now(),
        );
        match outcome {
            ClickOutcome::Session(session) => {
                self.open_in_gui(window, &session, time_ms);
            }
            ClickOutcome::DoneSession(session) => {
                if self.open_in_gui(window, &session, time_ms) {
                    self.crowd.acknowledge_session(&session, &self.reports);
                }
            }
            ClickOutcome::Gui => {
                self.gui_launches
                    .open(&gui_launch::GuiTarget::Main, self.port, time_ms, window);
            }
        }
    }
}

/// What moves Mimo's window apart from his walk, one thing at a time: the pointer holding him, or
/// the throw or drop he flies in until he lands.
enum Motion {
    Resting,
    Held(ThrowDrag),
    Flying(Flight),
}

enum GrabRelease {
    NotHeld,
    Dropped,
    Clicked,
}

struct Interaction {
    /// Where Mimo's window is now.
    position: WindowPosition,
    /// Where Mimo's window rests on his floor; `position` leaves it only while he is held or
    /// flying.
    home: WindowPosition,
    /// Mimo's frame at 100%; his canvas and window follow from it at `scale`.
    frame: FrameSize,
    scale: Scale,
    look: PetLook,
    is_look_changed: bool,
    bounds: Bounds,
    /// The monitor holding Mimo's walking area, which he follows when monitors join, leave, or
    /// move.
    monitor: Monitor,
    position_path: Option<PathBuf>,
    picker: Option<BoundsPicker>,
    motion: Motion,
    drag_target: Option<WindowPosition>,
    next_drag_move: Instant,
    is_present_forced: bool,
    /// Whether the card of waiting sessions shows beside Mimo.
    hover: HoverCard,
}

impl Interaction {
    fn next_input_wait(
        &self,
        next_frame: Option<Instant>,
        next_hidden_check: Instant,
        is_usage_dragging: bool,
    ) -> Duration {
        let mut next_wake =
            next_frame.map_or(next_hidden_check, |frame| frame.min(next_hidden_check));
        if self.drag_target.is_some() {
            next_wake = next_wake.min(self.next_drag_move);
        }
        if is_usage_dragging {
            next_wake = next_wake.min(Instant::now() + DRAG_MOVE_INTERVAL);
        }
        if let Some(deadline) = self.hover.deadline() {
            next_wake = next_wake.min(deadline);
        }
        next_wake.saturating_duration_since(Instant::now())
    }

    fn new(
        position: WindowPosition,
        frame: FrameSize,
        scale: Scale,
        bounds: Bounds,
        monitor: Monitor,
        position_path: Option<PathBuf>,
    ) -> Self {
        Self {
            position,
            home: position,
            frame,
            scale,
            look: saved::load(saved::LOOK_FILE_NAME).unwrap_or_default(),
            is_look_changed: false,
            bounds,
            monitor,
            position_path,
            picker: None,
            motion: Motion::Resting,
            drag_target: None,
            next_drag_move: Instant::now(),
            is_present_forced: true,
            hover: HoverCard::new(),
        }
    }

    fn track_drag(&mut self, pointer: (i32, i32), time_ms: u32) {
        let Motion::Held(drag) = &mut self.motion else {
            return;
        };
        let target = drag.move_to(pointer, time_ms);
        if drag.is_dragging(self.scale) {
            self.drag_target = Some(target);
        }
    }

    fn poll(
        &mut self,
        desk_window: &mut DeskWindow,
        usage_widget: &mut UsageWidget,
        stage: &mut Stage,
        desk_control: &mut DeskControl,
        (sessions, usage): (&mut Sessions, &UsageMonitor),
        is_pet_visible: bool,
    ) -> anyhow::Result<PetControl> {
        self.poll_picker(desk_window, stage);
        let mut control = PetControl::Continue;
        let mut is_drag_ended = false;
        let mut inputs = desk_window.poll_events()?;
        inputs.extend(desk_control.poll());
        let widget_poll = usage_widget
            .poll(self.menu_settings(usage_widget, is_pet_visible), || {
                sessions.menu_status(usage)
            })?;
        inputs.extend(widget_poll.inputs);
        for input in inputs {
            let (action, time_ms) = match input {
                DeskInput::GrabStart { pointer, time_ms } => {
                    self.motion = Motion::Held(ThrowDrag::begin(
                        pointer,
                        self.drag_target.unwrap_or(self.position),
                        time_ms,
                    ));
                    continue;
                }
                DeskInput::PointerMoved { pointer, time_ms } => {
                    self.track_drag(pointer, time_ms);
                    continue;
                }
                DeskInput::GrabEnd { pointer, time_ms } => {
                    is_drag_ended |=
                        self.end_grab(pointer, time_ms, desk_window, stage, sessions)?;
                    continue;
                }
                DeskInput::MenuRequested { pointer, time_ms } => {
                    let release = self.release_drag(pointer, time_ms, desk_window, stage)?;
                    is_drag_ended |= !matches!(release, GrabRelease::NotHeld);
                    self.open_menu(
                        desk_window,
                        pointer,
                        self.menu_settings(usage_widget, is_pet_visible),
                        sessions,
                        usage,
                    );
                    continue;
                }
                DeskInput::Crossed { target, is_inside } => {
                    self.hover.cross(target, is_inside);
                    continue;
                }
                DeskInput::Action(action) => (action, None),
                DeskInput::Chosen { action, time_ms } => (action, Some(time_ms)),
                DeskInput::Exposed => {
                    self.is_present_forced = true;
                    continue;
                }
                DeskInput::MonitorsChanged => {
                    self.follow_monitors(desk_window, usage_widget, stage);
                    continue;
                }
            };
            let action_name = format!("{action:?}");
            // A choice that cannot be carried out leaves Mimo as he was; a lost X connection
            // still stops him at the next poll.
            let next_control = self
                .handle_action(action, time_ms, desk_window, usage_widget, stage, sessions)
                .unwrap_or_else(|error| {
                    eprintln!("could not carry out {action_name}: {error:#}");
                    PetControl::Continue
                });
            let next_control = match next_control {
                PetControl::ShowForPicker if is_pet_visible => PetControl::Continue,
                PetControl::ShowForPicker => PetControl::Show,
                next_control => next_control,
            };
            control = match next_control {
                PetControl::Continue => control,
                PetControl::Quit => return Ok(next_control),
                _ => next_control,
            };
        }
        if let Motion::Held(drag) = &mut self.motion
            && drag.pick_up_due(self.scale)
        {
            stage.pick_up();
        }
        if (is_drag_ended || Instant::now() >= self.next_drag_move)
            && let Some(target) = self
                .drag_target
                .take()
                .filter(|target| *target != self.position)
        {
            self.move_drag(desk_window, stage, target)?;
        }
        if is_drag_ended && let Some(path) = &self.position_path {
            save_position(path, self.home);
        }
        let is_card_blocked = !is_pet_visible
            || desk_window.is_menu_open()
            || usage_widget.is_menu_open()
            || matches!(&self.motion, Motion::Held(drag) if drag.is_dragging(self.scale));
        self.follow_card(desk_window, stage, sessions, is_card_blocked);
        Ok(control)
    }

    /// Shows or closes the card of waiting sessions as the pointer and the sessions have it now.
    fn follow_card(
        &mut self,
        desk_window: &mut DeskWindow,
        stage: &Stage,
        sessions: &Sessions,
        is_blocked: bool,
    ) {
        let surroundings = Surroundings {
            is_any_waiting: !sessions.waiting.is_empty(),
            is_blocked,
        };
        if self.hover.advance(Instant::now(), surroundings) {
            let place = CardPlace {
                pet: self.pet_rect(desk_window, stage),
                monitor: self.monitor.rect,
                scale: self.scale,
            };
            desk_window.show_card(sessions.waiting_rows(), place);
        } else {
            desk_window.close_card();
        }
    }

    /// Carries out `action`, which a user's input at `time_ms` chose when it is known.
    fn handle_action(
        &mut self,
        action: MenuAction,
        time_ms: Option<u32>,
        desk_window: &mut DeskWindow,
        usage_widget: &mut UsageWidget,
        stage: &mut Stage,
        sessions: &mut Sessions,
    ) -> anyhow::Result<PetControl> {
        let mut control = PetControl::Continue;
        match action {
            MenuAction::OpenSession(session) => {
                self.hover.dismiss();
                sessions.open_in_gui(desk_window, &session, time_ms);
            }
            MenuAction::OpenSessions => {
                sessions.open_relevant(desk_window, time_ms);
            }
            MenuAction::OpenSettings => {
                sessions.gui_launches.open(
                    &gui_launch::GuiTarget::Settings,
                    sessions.port,
                    time_ms,
                    desk_window,
                );
            }
            MenuAction::SetBothVisible(is_visible) => {
                usage_widget.set_visible(is_visible)?;
                control = if is_visible {
                    PetControl::Show
                } else {
                    PetControl::Hide
                };
            }
            MenuAction::SetUsageVisible(is_visible) => {
                usage_widget.set_visible(is_visible)?;
            }
            MenuAction::SetUsageStyle(style) => usage_widget.set_style(style),
            MenuAction::SetUsageAttachment(attachment) => usage_widget.set_attachment(attachment),
            MenuAction::SetUsageFiveHourShown(is_shown) => {
                usage_widget.set_five_hour_shown(is_shown);
            }
            MenuAction::SetUsageScale(scale) => usage_widget.set_scale(scale),
            MenuAction::SetPetVisible(true) => control = PetControl::Show,
            MenuAction::SetPetVisible(false) => control = PetControl::Hide,
            MenuAction::ResetPetPosition => {
                self.reset(desk_window, stage)?;
                control = PetControl::Show;
            }
            MenuAction::ResetUsagePosition => {
                usage_widget.reset_position()?;
            }
            MenuAction::SetScale(scale) => {
                self.update_bounds(desk_window, stage, self.bounds, scale)?;
            }
            MenuAction::SetLook(look) => {
                self.look = look;
                stage.set_look(look);
                self.is_look_changed = true;
                saved::save(saved::LOOK_FILE_NAME, &look);
            }
            MenuAction::FloorBottom => {
                self.update_bounds(
                    desk_window,
                    stage,
                    Bounds {
                        floor: Floor::Bottom,
                        ..self.bounds
                    },
                    self.scale,
                )?;
            }
            MenuAction::WalkDefaultWidth => {
                self.update_bounds(
                    desk_window,
                    stage,
                    Bounds {
                        walking: WalkingArea::Frame,
                        ..self.bounds
                    },
                    self.scale,
                )?;
            }
            MenuAction::WalkScreen => {
                self.update_bounds(
                    desk_window,
                    stage,
                    Bounds {
                        walking: WalkingArea::Screen,
                        ..self.bounds
                    },
                    self.scale,
                )?;
            }
            MenuAction::ChooseFloor => {
                self.open_picker(desk_window, SelectionKind::Floor);
                control = PetControl::ShowForPicker;
            }
            MenuAction::ChooseWalkRange => {
                self.open_picker(desk_window, SelectionKind::WalkRange);
                control = PetControl::ShowForPicker;
            }
            MenuAction::Quit => return Ok(PetControl::Quit),
        }
        Ok(control)
    }

    /// Ends a grab; a click rather than a drag acts as `click::click_outcome` decides.
    fn end_grab(
        &mut self,
        pointer: (i32, i32),
        time_ms: u32,
        window: &mut DeskWindow,
        stage: &mut Stage,
        sessions: &mut Sessions,
    ) -> anyhow::Result<bool> {
        let release = self.release_drag(pointer, time_ms, window, stage)?;
        if matches!(release, GrabRelease::Clicked) {
            self.hover.dismiss();
            sessions.open_relevant(window, Some(time_ms));
        }
        Ok(!matches!(release, GrabRelease::NotHeld))
    }

    fn open_menu(
        &mut self,
        window: &mut DeskWindow,
        pointer: (i32, i32),
        settings: MenuSettings,
        sessions: &Sessions,
        usage: &UsageMonitor,
    ) {
        self.hover.dismiss();
        window.open_menu(pointer, settings, &sessions.menu_status(usage));
    }

    fn menu_settings(&self, usage_widget: &UsageWidget, is_pet_visible: bool) -> MenuSettings {
        MenuSettings {
            is_pet_visible,
            is_usage_visible: usage_widget.is_visible(),
            scale: self.scale,
        }
    }

    fn desk_settings(&self, usage_widget: &UsageWidget, is_pet_visible: bool) -> DeskSettings {
        let (floor, walking) = control::bounds_choices(self.bounds);
        DeskSettings {
            is_pet_visible,
            is_usage_visible: usage_widget.is_visible(),
            scale: self.scale,
            look: self.look,
            usage_style: usage_widget.style(),
            usage_attachment: usage_widget.attachment(),
            is_usage_five_hour_shown: usage_widget.is_five_hour_shown(),
            usage_scale: usage_widget.scale(),
            floor,
            walking,
        }
    }

    fn pet_anchor(&self, window: &DeskWindow, stage: &Stage) -> PetAnchor {
        let factor = window.pixel_repeat().factor();
        PetAnchor {
            feet: WindowPosition {
                x: screen_coordinate(self.position.x, stage.x_px() * factor),
                y: screen_coordinate(self.position.y, stage.feet_y_px() * factor),
            },
            top_px: self.position.y,
            half_width_px: screen_coordinate(
                0,
                f32::from(crate::pose::HALF_SPAN) * window.layout().scale_px * factor,
            ),
            monitor: self.monitor.rect,
        }
    }

    /// Mimo's own column of his window, which the hover card opens beside: the window spans his
    /// whole walking area.
    fn pet_rect(&self, window: &DeskWindow, stage: &Stage) -> ScreenRect {
        let anchor = self.pet_anchor(window, stage);
        let half_width_px = anchor.half_width_px.max(0);
        ScreenRect {
            x: anchor.feet.x.saturating_sub(half_width_px),
            y: self.position.y,
            width: half_width_px.unsigned_abs().saturating_mul(2),
            height: u32::from(window.size().height_px),
        }
    }

    fn move_drag(
        &mut self,
        window: &mut DeskWindow,
        stage: &mut Stage,
        target: WindowPosition,
    ) -> anyhow::Result<()> {
        window.move_to(target)?;
        window.raise()?;
        if matches!(self.motion, Motion::Held(_)) {
            stage.carry_by((
                i32::try_from(
                    window
                        .pixel_repeat()
                        .canvas_px(i64::from(target.x.saturating_sub(self.position.x))),
                )?,
                i32::try_from(
                    window
                        .pixel_repeat()
                        .canvas_px(i64::from(target.y.saturating_sub(self.position.y))),
                )?,
            ));
        }
        self.position = target;
        self.next_drag_move = Instant::now() + DRAG_MOVE_INTERVAL;
        Ok(())
    }

    fn follow_monitors(
        &mut self,
        desk_window: &mut DeskWindow,
        usage_widget: &mut UsageWidget,
        stage: &mut Stage,
    ) {
        let followed = self
            .follow_monitor(desk_window, stage)
            .and_then(|is_moved| {
                if is_moved {
                    self.update_bounds(desk_window, stage, self.bounds, self.scale)?;
                }
                usage_widget.fit_on_screen()
            });
        if let Err(error) = followed {
            eprintln!("could not follow the monitors: {error:#}");
        }
    }

    fn fit_on_screen(
        &mut self,
        desk_window: &mut DeskWindow,
        stage: &mut Stage,
    ) -> anyhow::Result<()> {
        self.follow_monitor(desk_window, stage)?;
        self.update_bounds(desk_window, stage, self.bounds, self.scale)
    }

    /// Carries Mimo and his bounds to where his monitor is now, or to the primary monitor once
    /// his monitor is gone, and reports whether they moved. While no monitor is on, he stays put
    /// for them to come back.
    fn follow_monitor(
        &mut self,
        desk_window: &mut DeskWindow,
        stage: &mut Stage,
    ) -> anyhow::Result<bool> {
        let Some(layout) = desk_window.monitor_layout_if_on()? else {
            return Ok(false);
        };
        let monitor = layout.find(&self.monitor.name).clone();
        if monitor == self.monitor {
            return Ok(false);
        }
        self.cancel_drag(desk_window, stage)?;
        let bounds = self.bounds.on_monitor(self.monitor.rect, monitor.rect)?;
        // Moving the window with the monitor first keeps Mimo's spot within it.
        let home = self.monitor.rect.carry_to(monitor.rect, self.home);
        desk_window.move_to(home)?;
        self.position = home;
        self.home = home;
        self.bounds = bounds;
        self.monitor = monitor;
        Ok(true)
    }

    fn release_drag(
        &mut self,
        pointer: (i32, i32),
        time_ms: u32,
        window: &mut DeskWindow,
        stage: &mut Stage,
    ) -> anyhow::Result<GrabRelease> {
        let drag = match mem::replace(&mut self.motion, Motion::Resting) {
            Motion::Held(drag) => drag,
            motion => {
                self.motion = motion;
                return Ok(GrabRelease::NotHeld);
            }
        };
        let Release {
            position: dropped,
            velocity,
            is_click,
        } = drag.release(pointer, time_ms, self.scale);
        if is_click && self.position == self.home {
            self.drag_target = None;
            return Ok(GrabRelease::Clicked);
        }
        let dropped = if is_click { self.position } else { dropped };
        let dropped = self.move_to_drop_monitor(pointer, dropped, window, stage)?;
        let factor = window.pixel_repeat().factor();
        let art_scale_px = window.layout().scale_px * factor;
        let now = Instant::now();
        let screen_x = bounds::to_f32_signed(dropped.x) + stage.x_px() * factor;
        let x = stage.clamp_x_px(bounds::local_x(screen_x, self.home, window.pixel_repeat()));
        let landing = WindowPosition {
            x: screen_coordinate(self.home.x, (x - stage.x_px()) * factor),
            y: self.home.y,
        };
        let thrown = match velocity {
            Some(velocity) => {
                let ceiling_y = self.monitor.rect.y;
                let flight_bounds = FlightBounds::new(
                    screen_coordinate(self.home.x, (stage.clamp_x_px(0.0) - stage.x_px()) * factor),
                    screen_coordinate(
                        self.home.x,
                        (stage.clamp_x_px(f32::MAX) - stage.x_px()) * factor,
                    ),
                    ceiling_y,
                    self.home.y,
                );
                flight_bounds.and_then(|bounds| {
                    Throw::new(dropped, velocity, bounds, art_scale_px, self.scale, now)
                })
            }
            None => None,
        };
        self.motion = Motion::Flying(thrown.map_or_else(
            || Flight::Drop(Fall::new(dropped, landing, art_scale_px, now)),
            Flight::Throw,
        ));
        self.drag_target = Some(dropped);
        stage.fall();
        Ok(if is_click {
            GrabRelease::Clicked
        } else {
            GrabRelease::Dropped
        })
    }

    fn move_to_drop_monitor(
        &mut self,
        pointer: (i32, i32),
        mut dropped: WindowPosition,
        window: &mut DeskWindow,
        stage: &mut Stage,
    ) -> anyhow::Result<WindowPosition> {
        let layout = window.monitor_layout()?;
        let target = layout
            .containing((i64::from(pointer.0), i64::from(pointer.1)))
            .unwrap_or(&self.monitor);
        if *target == self.monitor {
            return Ok(dropped);
        }
        let bounds = self.bounds.on_monitor(self.monitor.rect, target.rect)?;
        let placed = bounds.place(self.frame, self.scale, dropped, target.rect)?;
        let x = stage.x_px();
        window.configure(placed.size, window.pixel_repeat(), dropped)?;
        stage.relocate(window.layout(), x);
        dropped.x = screen_coordinate(
            dropped.x,
            (x - stage.x_px()) * window.pixel_repeat().factor(),
        );
        self.home = placed.position;
        self.bounds = bounds;
        self.monitor = target.clone();
        self.is_present_forced = true;
        bounds.save();
        saved::save(saved::MONITOR_FILE_NAME, &self.monitor);
        Ok(dropped)
    }

    fn advance_flight(&mut self, window: &DeskWindow, stage: &mut Stage, now: Instant) -> bool {
        let Motion::Flying(flight) = &mut self.motion else {
            return false;
        };
        let (position, is_landing) = flight.advance(now);
        self.position = if is_landing {
            self.motion = Motion::Resting;
            self.land(position, window, stage);
            self.home
        } else {
            position
        };
        is_landing
    }

    fn land(&self, dropped: WindowPosition, window: &DeskWindow, stage: &mut Stage) {
        let x = bounds::to_f32_signed(dropped.x) + stage.x_px() * window.pixel_repeat().factor();
        stage.relocate(
            window.layout(),
            bounds::local_x(x, self.home, window.pixel_repeat()),
        );
        stage.put_down();
    }

    fn cancel_drag(&mut self, window: &mut DeskWindow, stage: &mut Stage) -> anyhow::Result<()> {
        self.picker = None;
        self.drag_target = None;
        let motion = mem::replace(&mut self.motion, Motion::Resting);
        if !matches!(motion, Motion::Resting) {
            self.land(self.position, window, stage);
            window.move_to(self.home)?;
            self.position = self.home;
        }
        Ok(())
    }

    fn update_bounds(
        &mut self,
        window: &mut DeskWindow,
        stage: &mut Stage,
        bounds: Bounds,
        scale: Scale,
    ) -> anyhow::Result<()> {
        let placed = bounds.place(self.frame, scale, self.home, self.monitor.rect)?;
        self.apply_placement(window, stage, bounds, scale, placed)
    }

    fn apply_placement(
        &mut self,
        window: &mut DeskWindow,
        stage: &mut Stage,
        bounds: Bounds,
        scale: Scale,
        placed: bounds::Placement,
    ) -> anyhow::Result<()> {
        let pixel_repeat = scale.pixel_repeat();
        if placed.position != self.position
            || placed.size != window.size_base()
            || pixel_repeat != window.pixel_repeat()
        {
            let x = bounds::to_f32_signed(self.position.x)
                + stage.x_px() * window.pixel_repeat().factor();
            window.configure(placed.size, pixel_repeat, placed.position)?;
            stage.relocate(
                window.layout(),
                bounds::local_x(x, placed.position, pixel_repeat),
            );
        }
        self.position = placed.position;
        self.home = placed.position;
        if scale != self.scale {
            // A picker measured for the old size would refuse a range the new one fits.
            self.picker = None;
        }
        self.bounds = bounds;
        self.scale = scale;
        self.motion = Motion::Resting;
        self.drag_target = None;
        stage.put_down();
        self.is_present_forced = true;
        saved::save(saved::SCALE_FILE_NAME, &scale);
        self.save_placement();
        Ok(())
    }

    fn save_placement(&self) {
        self.bounds.save();
        saved::save(saved::MONITOR_FILE_NAME, &self.monitor);
        if let Some(path) = &self.position_path {
            save_position(path, self.home);
        }
    }

    fn reset(&mut self, window: &mut DeskWindow, stage: &mut Stage) -> anyhow::Result<()> {
        let primary = window.monitor_layout()?.primary().clone();
        let size = self.scale.size(self.frame)?;
        let home = place::default_position(
            primary.rect,
            u32::from(size.width_px),
            u32::from(size.height_px),
        );
        let bounds = Bounds::default();
        let placed = bounds.place(self.frame, self.scale, home, primary.rect)?;
        self.monitor = primary;
        self.apply_placement(window, stage, bounds, self.scale, placed)
    }

    fn open_picker(&mut self, window: &DeskWindow, kind: SelectionKind) {
        match self.new_picker(window, kind) {
            Ok(picker) => self.picker = Some(picker),
            Err(error) => eprintln!("could not open Mimo's bounds picker: {error:#}"),
        }
    }

    fn new_picker(&self, window: &DeskWindow, kind: SelectionKind) -> anyhow::Result<BoundsPicker> {
        BoundsPicker::open(
            self.monitor.rect,
            kind,
            self.home.y + i32::from(window.size().height_px),
            WalkRange::new(self.home.x, self.home.x + i32::from(window.size().width_px))
                .map_err(anyhow::Error::msg)?,
            u32::try_from(bounds::minimum_width_px(self.frame, self.scale))?,
            window.size().height_px,
        )
    }

    fn poll_picker(&mut self, window: &mut DeskWindow, stage: &mut Stage) {
        let Some(picker) = &mut self.picker else {
            return;
        };
        let outcome = match picker.poll() {
            Ok(outcome) => outcome,
            Err(error) => {
                eprintln!("closed Mimo's bounds picker, which stopped working: {error:#}");
                self.picker = None;
                return;
            }
        };
        if matches!(outcome, PickerOutcome::Open) {
            return;
        }
        self.picker = None;
        let mut bounds = self.bounds;
        match outcome {
            PickerOutcome::Selected(Selection::Floor(y)) => bounds.floor = Floor::At(y),
            PickerOutcome::Selected(Selection::WalkRange(range)) => {
                bounds.walking = WalkingArea::Custom(range);
            }
            PickerOutcome::Open | PickerOutcome::Cancel => return,
        }
        if let Err(error) = self.update_bounds(window, stage, bounds, self.scale) {
            eprintln!("could not apply Mimo's chosen bounds: {error:#}");
        }
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "bounded local sprite offsets are rounded to physical pixels"
)]
fn screen_coordinate(origin: i32, offset_px: f32) -> i32 {
    origin.saturating_add(offset_px.round() as i32)
}

/// Opens Mimo and his usage line where they were saved, within `layout`; Mimo's window reports
/// monitor changes from then on.
fn open_windows(
    size: FrameSize,
    layout: &MonitorLayout,
) -> anyhow::Result<(DeskWindow, UsageWidget, Interaction)> {
    let position_path = saved::state_path(saved::POSITION_FILE_NAME);
    let saved_position = position_path
        .as_deref()
        .and_then(saved::read)
        .and_then(|text| parse_position(&text));
    let scale = saved_scale();
    let (desk_window, position, bounds, monitor) =
        place_and_open(size, scale, saved_position, layout)?;
    if let Err(error) = desk_window.watch_monitors() {
        eprintln!("Mimo will not follow monitor changes: {error:#}");
    }
    let usage_widget = UsageWidget::open(
        position,
        desk_window.size(),
        saved_position.unwrap_or(position),
        &monitor,
        scale,
        layout,
    )?;
    let interaction = Interaction::new(position, size, scale, bounds, monitor, position_path);
    // Saved coordinates belong to the saved monitor, so they are saved again with it.
    interaction.save_placement();
    Ok((desk_window, usage_widget, interaction))
}

/// Opens Mimo where he was saved: on his saved monitor wherever it is now, or on the primary
/// monitor once it is gone. Older saves without a monitor belong to the monitor under them.
fn place_and_open(
    size: FrameSize,
    scale: Scale,
    saved_position: Option<WindowPosition>,
    layout: &MonitorLayout,
) -> anyhow::Result<(DeskWindow, WindowPosition, Bounds, Monitor)> {
    let scaled_size = scale.size(size)?;
    let (width, height) = (
        u32::from(scaled_size.width_px),
        u32::from(scaled_size.height_px),
    );
    let (saved_position, source) = saved_position.map_or_else(
        || {
            let primary = layout.primary();
            (
                place::default_position(primary.rect, width, height),
                primary.clone(),
            )
        },
        |position| {
            let monitor = saved::load::<Monitor>(saved::MONITOR_FILE_NAME)
                .unwrap_or_else(|| layout.at(centre(position, width, height)).clone());
            (position, monitor)
        },
    );
    let monitor = layout.find(&source.name).clone();
    let anchor = monitor.rect.settle(
        source.rect.carry_to(monitor.rect, saved_position),
        width,
        height,
    );
    let (bounds, placed) = Bounds::load()
        .on_monitor(source.rect, monitor.rect)
        .and_then(|bounds| Ok((bounds, bounds.place(size, scale, anchor, monitor.rect)?)))
        .or_else(|error| {
            eprintln!("Mimo's saved walking bounds no longer fit, so he starts with the defaults: {error:#}");
            let bounds = Bounds::default();
            anyhow::Ok((bounds, bounds.place(size, scale, anchor, monitor.rect)?))
        })?;
    let position = placed.position;
    let mut desk_window = DeskWindow::open(placed.size, scale.pixel_repeat(), position, "Mimo")?;
    desk_window.show()?;
    Ok((desk_window, position, bounds, monitor))
}

fn set_visible(desk_window: &mut DeskWindow, is_visible: bool) -> anyhow::Result<()> {
    if is_visible {
        desk_window.hide()?;
        desk_window.show()
    } else {
        desk_window.hide()
    }
}

fn saved_scale() -> Scale {
    saved::load(saved::SCALE_FILE_NAME).unwrap_or_default()
}

fn save_position(position_path: &Path, position: WindowPosition) {
    saved::save_bytes(position_path, format_position(position).as_bytes());
}

fn seed(process_id: u32) -> u64 {
    let nanoseconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.subsec_nanos());
    (u64::from(process_id) << 32) ^ u64::from(nanoseconds)
}

/// Opens the GUI from the pet's view commands.
pub fn open_gui(settings: bool) -> anyhow::Result<()> {
    gui_launch::open_from_cli(&if settings {
        gui_launch::GuiTarget::Settings
    } else {
        gui_launch::GuiTarget::Main
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pose_clock_keeps_its_grid_and_skips_poses_it_fell_behind_on() {
        let start = Instant::now();
        let mut clock = PoseClock::new(start);

        assert_eq!(clock.take_due(start), Some(Duration::ZERO));
        assert_eq!(clock.next, start + POSE_INTERVAL);

        let early = start + POSE_INTERVAL / 2;
        assert_eq!(clock.take_due(early), None);
        assert_eq!(clock.next, start + POSE_INTERVAL);

        let late = start + POSE_INTERVAL + POSE_INTERVAL / 3;
        assert_eq!(clock.take_due(late), Some(late - start));
        assert_eq!(clock.next, start + 2 * POSE_INTERVAL);

        let stalled = start + 10 * POSE_INTERVAL;
        assert_eq!(clock.take_due(stalled), Some(stalled - late));
        assert_eq!(clock.next, stalled + POSE_INTERVAL);
    }

    #[test]
    fn a_pose_taken_off_the_grid_starts_the_grid_again() {
        let start = Instant::now();
        let mut clock = PoseClock::new(start);
        clock.take_due(start);

        let landing = start + POSE_INTERVAL / 4;
        assert_eq!(clock.take_now(landing), POSE_INTERVAL / 4);
        assert_eq!(clock.take_due(start + POSE_INTERVAL), None);
        assert_eq!(clock.take_due(landing + POSE_INTERVAL), Some(POSE_INTERVAL));
    }
}
