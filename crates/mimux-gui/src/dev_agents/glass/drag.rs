//! `--drag-log` for the glass scenes: drags the column's edge with
//! [emulated input](crate::dev_input), as a person drags it: out past the widest the column may
//! grow, back in past its narrowest, and out again before letting go. Each drawn frame goes to the
//! log: the pointer and the column's edge in stage pixels, where the pointer holds the edge, the
//! pointer events the frame took, how long its layout and paint took, and how many snapshots the
//! terminal frame it showed trailed the window's geometry by. The scene fails when a frame's edge
//! strays from where the pointer holds it or the grid reflows other than once, as the drag ends.
//!
//! Then it fades the column's glass out and in, and narrows and widens the window a step each
//! frame, logging each frame's terminal width and trail into the log's `-motion` sibling, and fails
//! when the window did not resize. Last it stands still until [the geometry
//! wait](crate::render_thread) would wait again, and narrows and widens the window once more.
//! Throughout, [a frame probe](wait_promises) follows the geometry wait, and the scene fails when
//! the wait broke one of its promises; the trails it allows under load are reported with how late
//! their frames came and the load.

mod wait_promises;

use std::{
    cell::{Cell, RefCell},
    fmt::Write as _,
    path::{Path, PathBuf},
    rc::{Rc, Weak},
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::Context as _;
use gtk4::{gdk, glib, graphene, prelude::*};

use self::wait_promises::{WaitProbe, judge};
use super::frame_budget::load_average;
use crate::{
    agents_column::AgentsColumn,
    dev_input::{EmulatedInput, InputStep},
    frame_probe::FrameProbe,
    render_thread::SKIPPING_AFTER_LATE_MAX,
    terminal_surface::TerminalSurface,
};

/// How far the pointer moves between two of its events, in stage pixels.
const STEP_PX: f64 = 5.0;
/// The time between two pointer events, about a 125 Hz mouse's.
const STEP_INTERVAL: Duration = Duration::from_millis(8);
/// How long the pointer rests before its button goes down or up.
const BUTTON_REST: Duration = Duration::from_millis(100);
/// How far right of the column's edge the drag presses; the edge keeps that distance from the
/// pointer.
const GRAB_OFFSET_PX: f64 = 3.0;
/// How far past the column's limits the drag reaches before turning back.
const OVERSHOOT_PX: f64 = 160.0;
/// The nearest the drag comes to the stage's start edge.
const STAGE_MARGIN_PX: f64 = 20.0;
/// How far a frame's edge may stand from where the pointer holds it: the width is whole pixels.
const DEVIATION_MAX_PX: f64 = 1.0;
/// Long enough for the grid to reflow and the window to draw once the drag ends.
const RELEASE_SETTLE: Duration = Duration::from_millis(800);
/// Longer than the column's glass fade.
const FADE_SETTLE: Duration = Duration::from_millis(600);
/// How far the window narrows, a step each frame, and widens again.
const RESIZE_STEP_PX: i32 = 8;
const RESIZE_STEPS: i32 = 30;
/// Bounds the wait for each frame of the window's resize.
const RESIZE_FRAME_WAIT_MAX: Duration = Duration::from_millis(500);
/// How much longer than a stopped geometry wait takes to return the scene stands still, for the
/// frames of the last geometries to arrive first.
const STAND_STILL_MARGIN: Duration = Duration::from_millis(250);
const HANDLE_CLASS: &str = "agents-column-handle";

/// What the drag needs from the scene.
pub(super) struct DragScene {
    pub(super) window: gtk4::ApplicationWindow,
    pub(super) stage: gtk4::Overlay,
    /// The column's narrowest width.
    pub(super) width_min: u32,
    /// The width the column leaves the terminal beside it.
    pub(super) terminal_width_min: u32,
    /// How often the terminal's grid reflowed.
    pub(super) reflows: Rc<Cell<u32>>,
    pub(super) surface: Weak<TerminalSurface<()>>,
    pub(super) column: Weak<AgentsColumn>,
    pub(super) log: PathBuf,
}

/// The column's narrowest and widest widths on the stage, in stage pixels.
#[derive(Clone, Copy, Debug)]
struct WidthLimits {
    min: f64,
    max: f64,
}

/// What the window drew in one frame.
#[derive(Clone, Copy, Debug)]
struct DragFrame {
    time_us: i64,
    /// The pointer's last position, in stage pixels.
    pointer_x: Option<f64>,
    pressed: bool,
    /// The middle of the column's resize handle, in stage pixels.
    edge_x: f64,
    /// Pointer events since the frame before.
    events: u32,
    layout: Duration,
    paint: Duration,
    reflows: u32,
    /// How many snapshots the terminal frame the frame showed trailed the window's geometry by.
    terminal_trail: u32,
}

/// What the pointer did, as the window heard it.
#[derive(Default)]
struct PointerTrail {
    pointer_x: Option<f64>,
    pressed: bool,
    /// The pointer's and the edge's positions as the button went down.
    press: Option<(f64, f64)>,
    events: u32,
}

/// Drags the column's edge, moves the glass and the window, and checks what the window drew and
/// how the geometry wait went meanwhile.
pub(super) async fn run(scene: DragScene) -> anyhow::Result<()> {
    let input = EmulatedInput::connect(&scene.window).await?;
    let handle = find_by_class(scene.stage.upcast_ref(), HANDLE_CLASS)
        .context("the column has no resize handle")?;
    let edge_x = edge_x(&handle, &scene.stage).context("the resize handle is not on the stage")?;
    let origin = stage_origin(&scene).context("the stage is not in the window")?;
    let clock = scene
        .window
        .frame_clock()
        .context("the window has no frame clock")?;
    let limits = WidthLimits {
        min: f64::from(scene.width_min),
        max: f64::from(
            scene
                .stage
                .width()
                .unsigned_abs()
                .saturating_sub(scene.terminal_width_min)
                .max(scene.width_min),
        ),
    };
    let surface = scene.surface.upgrade().context("the terminal closed")?;
    let probe = Arc::new(WaitProbe::default());
    surface
        .widget()
        .set_frame_probe(Some(Arc::clone(&probe) as Arc<dyn FrameProbe>));
    let load_before = load_average();
    let trail = Rc::new(RefCell::new(PointerTrail::default()));
    follow_pointer(&scene, &handle, &trail);
    let frames = Rc::new(RefCell::new(Vec::new()));
    let signals = record_frames(&clock, &scene, &handle, &trail, &frames);
    let dragged = input
        .play(drag_steps(
            &drag_path(edge_x, limits),
            f64::from(scene.stage.height()) / 2.0,
            origin,
        ))
        .await
        .context("dragging the column's edge");
    glib::timeout_future(RELEASE_SETTLE).await;
    for signal in signals {
        clock.disconnect(signal);
    }
    dragged?;
    let press = trail
        .borrow()
        .press
        .context("the drag's press did not reach the window")?;
    report(&scene.log, &frames.borrow(), press, limits)?;
    check_motion(&scene, &clock).await?;
    let stood_still_at = stand_still_and_resize(&scene, &clock, &probe).await;
    surface.widget().set_frame_probe(None);
    let (snapshots, arrivals) = probe.records();
    let judgment = judge(&snapshots, &arrivals, stood_still_at);
    eprintln!(
        "{}",
        judgment.describe(&format!("{load_before} to {}", load_average()))
    );
    anyhow::ensure!(
        judgment.broken.is_empty(),
        "the geometry wait broke its promises: {:?}",
        judgment.broken
    );
    Ok(())
}

/// Stands still until a stopped geometry wait waits again, then narrows the window a step and
/// widens it back; the number of snapshots `probe` recorded before.
async fn stand_still_and_resize(
    scene: &DragScene,
    clock: &gdk::FrameClock,
    probe: &WaitProbe,
) -> usize {
    glib::timeout_future(SKIPPING_AFTER_LATE_MAX + STAND_STILL_MARGIN).await;
    let stood_still_at = probe.snapshot_count();
    let (width, height) = (scene.window.width(), scene.window.height());
    for narrowed in [RESIZE_STEP_PX, 0] {
        scene.window.set_default_size(width - narrowed, height);
        let _ = glib::future_with_timeout(RESIZE_FRAME_WAIT_MAX, next_paint(clock)).await;
    }
    glib::timeout_future(RELEASE_SETTLE).await;
    stood_still_at
}

/// The pointer's path in stage pixels from just right of the column's edge at `edge_x`: out past
/// the widest the column may grow, in past its narrowest, and out again to between them.
fn drag_path(edge_x: f64, limits: WidthLimits) -> Vec<f64> {
    let start = edge_x + GRAB_OFFSET_PX;
    let turns = [
        limits.max + GRAB_OFFSET_PX + OVERSHOOT_PX,
        (limits.min + GRAB_OFFSET_PX - OVERSHOOT_PX).max(STAGE_MARGIN_PX),
        f64::midpoint(limits.min, limits.max) + GRAB_OFFSET_PX,
    ];
    let mut path = vec![start];
    let mut from = start;
    for to in turns {
        let distance = to - from;
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a drag across the stage takes a few hundred steps"
        )]
        let steps = (distance.abs() / STEP_PX).ceil() as u32;
        path.extend((1..=steps).map(|step| from + distance * f64::from(step) / f64::from(steps)));
        from = to;
    }
    path
}

/// Presses at `path`'s first point, moves through the rest, and lets go, all at `pointer_y` and
/// on whole pixels; the stage lies at `origin` on the window's surface.
fn drag_steps(path: &[f64], pointer_y: f64, origin: (f64, f64)) -> Vec<InputStep> {
    let (origin_x, origin_y) = origin;
    let y = (origin_y + pointer_y).round();
    let surface_x = |x: f64| (origin_x + x).round();
    let mut steps = Vec::new();
    let mut points = path.iter();
    if let Some(&first) = points.next() {
        steps.extend([
            InputStep::move_to(surface_x(first), y),
            InputStep::Wait(BUTTON_REST),
            InputStep::Press,
        ]);
    }
    for &x in points {
        steps.extend([
            InputStep::Wait(STEP_INTERVAL),
            InputStep::move_to(surface_x(x), y),
        ]);
    }
    steps.extend([InputStep::Wait(BUTTON_REST), InputStep::Release]);
    steps
}

/// Follows the pointer's events as the window takes them, before any widget does.
fn follow_pointer(scene: &DragScene, handle: &gtk4::Widget, trail: &Rc<RefCell<PointerTrail>>) {
    let events = gtk4::EventControllerLegacy::new();
    events.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let window = scene.window.clone();
    let stage = scene.stage.clone();
    let handle = handle.clone();
    let trail = Rc::clone(trail);
    events.connect_event(move |_, event| {
        let kind = event.event_type();
        if !matches!(
            kind,
            gdk::EventType::MotionNotify
                | gdk::EventType::ButtonPress
                | gdk::EventType::ButtonRelease
        ) {
            return glib::Propagation::Proceed;
        }
        let pointer_x = event
            .position()
            .and_then(|(x, y)| stage_point(&window, &stage, x, y));
        let mut trail = trail.borrow_mut();
        trail.pointer_x = pointer_x.or(trail.pointer_x);
        trail.events += 1;
        match kind {
            gdk::EventType::ButtonPress => {
                trail.pressed = true;
                trail.press = pointer_x.zip(edge_x(&handle, &stage));
            }
            gdk::EventType::ButtonRelease => trail.pressed = false,
            _ => {}
        }
        glib::Propagation::Proceed
    });
    scene.window.add_controller(events);
}

/// When the phases of the frame in progress ended. The clock runs its update and layout phases
/// only in frames that asked for them, and before-paint and after-paint in every frame.
#[derive(Clone, Copy)]
struct FramePhases {
    started: Instant,
    updated: Option<Instant>,
    laid_out: Option<Instant>,
}

/// Times each frame's layout and paint and records what it drew once it drew it.
fn record_frames(
    clock: &gdk::FrameClock,
    scene: &DragScene,
    handle: &gtk4::Widget,
    trail: &Rc<RefCell<PointerTrail>>,
    frames: &Rc<RefCell<Vec<DragFrame>>>,
) -> Vec<glib::SignalHandlerId> {
    let phases = Rc::new(Cell::new(FramePhases {
        started: Instant::now(),
        updated: None,
        laid_out: None,
    }));
    let started = clock.connect_before_paint({
        let phases = Rc::clone(&phases);
        move |_| {
            phases.set(FramePhases {
                started: Instant::now(),
                updated: None,
                laid_out: None,
            });
        }
    });
    let updated = clock.connect_update({
        let phases = Rc::clone(&phases);
        move |_| {
            phases.set(FramePhases {
                updated: Some(Instant::now()),
                ..phases.get()
            });
        }
    });
    let laid_out = clock.connect_layout({
        let phases = Rc::clone(&phases);
        move |_| {
            phases.set(FramePhases {
                laid_out: Some(Instant::now()),
                ..phases.get()
            });
        }
    });
    let stage = scene.stage.clone();
    let handle = handle.clone();
    let trail = Rc::clone(trail);
    let frames = Rc::clone(frames);
    let reflows = Rc::clone(&scene.reflows);
    let surface = scene.surface.clone();
    let painted = clock.connect_after_paint(move |clock| {
        let now = Instant::now();
        let FramePhases {
            started,
            updated,
            laid_out,
        } = phases.get();
        let before_layout = updated.unwrap_or(started);
        let mut trail = trail.borrow_mut();
        frames.borrow_mut().push(DragFrame {
            time_us: clock.frame_time(),
            pointer_x: trail.pointer_x,
            pressed: trail.pressed,
            edge_x: edge_x(&handle, &stage).unwrap_or(f64::NAN),
            events: std::mem::take(&mut trail.events),
            layout: laid_out.map_or(Duration::ZERO, |laid_out| {
                laid_out.saturating_duration_since(before_layout)
            }),
            paint: now.saturating_duration_since(laid_out.unwrap_or(before_layout)),
            reflows: reflows.get(),
            terminal_trail: surface.upgrade().map_or(0, |surface| surface.frame_trail()),
        });
    });
    vec![started, updated, laid_out, painted]
}

/// How the drag went, over the frames drawn while the button was held.
#[derive(Debug, Default)]
struct DragSummary {
    frames: u32,
    /// The farthest a frame's edge stood from where the pointer held it.
    deviation_max_px: f64,
    /// Frames whose edge moved against where the pointer held it.
    backtracks: u32,
    pointer_events: u32,
    layout: Duration,
    layout_max: Duration,
    paint: Duration,
    first_us: Option<i64>,
    last_us: i64,
    reflows_at_press: Option<u32>,
    reflows_while_held: u32,
    /// Frames whose terminal frame lagged behind the column's glass.
    lagging: u32,
}

impl DragSummary {
    fn add(&mut self, frame: &DragFrame, held_at: f64, previous: Option<(f64, f64)>) {
        let reflows_at_press = *self.reflows_at_press.get_or_insert(frame.reflows);
        self.reflows_while_held = frame.reflows - reflows_at_press;
        self.frames += 1;
        self.deviation_max_px = self.deviation_max_px.max((frame.edge_x - held_at).abs());
        if let Some((held_before, edge_before)) = previous {
            let wanted = held_at - held_before;
            let moved = frame.edge_x - edge_before;
            if moved * wanted < 0.0 || (wanted == 0.0 && moved != 0.0) {
                self.backtracks += 1;
            }
        }
        self.pointer_events += frame.events;
        self.lagging += u32::from(frame.terminal_trail > 0);
        self.layout += frame.layout;
        self.layout_max = self.layout_max.max(frame.layout);
        self.paint += frame.paint;
        self.first_us.get_or_insert(frame.time_us);
        self.last_us = frame.time_us;
    }

    fn print(&self, reflows_by_end: u32) {
        let frames = f64::from(self.frames.max(1));
        let milliseconds_per_frame = |total: Duration| total.as_secs_f64() * 1_000.0 / frames;
        #[expect(
            clippy::cast_precision_loss,
            reason = "a drag's frame times are far within f64's exact range"
        )]
        let held_s = self
            .first_us
            .map_or(0.0, |first| (self.last_us - first) as f64 / 1_000_000.0);
        eprintln!(
            "drag: {} frames held over {held_s:.2} s ({:.1} per second), edge within {:.1} px of \
             the pointer's hold, {} frames moving against it, {} terminal frames lagging the \
             glass; per frame {:.2} pointer events, {:.2} ms layout (max {:.2} ms), {:.2} ms \
             paint; grid reflows: {} while held, {} by the end",
            self.frames,
            f64::from(self.frames) / held_s.max(f64::EPSILON),
            self.deviation_max_px,
            self.backtracks,
            self.lagging,
            f64::from(self.pointer_events) / frames,
            milliseconds_per_frame(self.layout),
            self.layout_max.as_secs_f64() * 1_000.0,
            milliseconds_per_frame(self.paint),
            self.reflows_while_held,
            reflows_by_end,
        );
    }
}

/// Writes the frames to `log_path` and checks them against the pointer, which pressed at the
/// first of `press` with the edge at the second, and the column's `limits`.
fn report(
    log_path: &Path,
    frames: &[DragFrame],
    press: (f64, f64),
    limits: WidthLimits,
) -> anyhow::Result<()> {
    let (press_x, press_edge_x) = press;
    let grab_offset = press_x - press_edge_x;
    let held_at = |pointer_x: f64| {
        (pointer_x - grab_offset)
            .round()
            .clamp(limits.min, limits.max)
    };
    let start_us = frames.first().map_or(0, |frame| frame.time_us);
    let mut log = String::from(
        "time_ms\tpointer_x\tpressed\tedge_x\theld_at_x\tdeviation_px\tevents\tlayout_ms\tpaint_ms\treflows\tterminal_trail\n",
    );
    let mut summary = DragSummary::default();
    let mut previous = None;
    for frame in frames {
        let held = frame.pointer_x.filter(|_| frame.pressed).map(held_at);
        let optional = |value: Option<f64>| value.map_or_else(String::new, |x| format!("{x:.1}"));
        #[expect(
            clippy::cast_precision_loss,
            reason = "a drag's frame times are far within f64's exact range"
        )]
        let time_ms = (frame.time_us - start_us) as f64 / 1_000.0;
        let _ = writeln!(
            log,
            "{time_ms:.1}\t{}\t{}\t{:.1}\t{}\t{}\t{}\t{:.2}\t{:.2}\t{}\t{}",
            optional(frame.pointer_x),
            u8::from(frame.pressed),
            frame.edge_x,
            optional(held),
            optional(held.map(|held| frame.edge_x - held)),
            frame.events,
            frame.layout.as_secs_f64() * 1_000.0,
            frame.paint.as_secs_f64() * 1_000.0,
            frame.reflows,
            frame.terminal_trail,
        );
        if let Some(held) = held {
            summary.add(frame, held, previous);
            previous = Some((held, frame.edge_x));
        }
    }
    std::fs::write(log_path, log).with_context(|| format!("writing {}", log_path.display()))?;
    let reflows_by_end = frames.last().map_or(0, |frame| {
        frame.reflows - summary.reflows_at_press.unwrap_or(frame.reflows)
    });
    summary.print(reflows_by_end);
    anyhow::ensure!(summary.frames > 0, "the drag drew no frames");
    anyhow::ensure!(
        summary.deviation_max_px <= DEVIATION_MAX_PX,
        "the column's edge strayed {:.1} px from the pointer's hold",
        summary.deviation_max_px
    );
    anyhow::ensure!(
        summary.reflows_while_held == 0 && reflows_by_end == 1,
        "the grid reflowed {} times during the drag and {reflows_by_end} by its end, not once \
         as it ended",
        summary.reflows_while_held
    );
    Ok(())
}

/// What the motion check moves.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Motion {
    ColumnFadingOut,
    ColumnFadingIn,
    WindowNarrowing,
    WindowWidening,
}

/// What the window drew in one frame of the motion check.
#[derive(Clone, Copy, Debug)]
struct MotionFrame {
    time_us: i64,
    motion: Motion,
    terminal_width_px: Option<u32>,
    terminal_trail: u32,
}

/// Fades the column's glass out and in, then narrows and widens the window a step each frame,
/// logging how far each frame's terminal frame trailed the window's geometry, and checks that
/// the window resized.
async fn check_motion(scene: &DragScene, clock: &gdk::FrameClock) -> anyhow::Result<()> {
    let column = scene.column.upgrade().context("the column closed")?;
    let motion = Rc::new(Cell::new(Motion::ColumnFadingOut));
    let frames: Rc<RefCell<Vec<MotionFrame>>> = Rc::default();
    let painted = clock.connect_after_paint({
        let motion = Rc::clone(&motion);
        let frames = Rc::clone(&frames);
        let surface = scene.surface.clone();
        move |clock| {
            let Some(surface) = surface.upgrade() else {
                return;
            };
            frames.borrow_mut().push(MotionFrame {
                time_us: clock.frame_time(),
                motion: motion.get(),
                terminal_width_px: surface.pixels().map(|pixels| pixels.width),
                terminal_trail: surface.frame_trail(),
            });
        }
    });
    column.show(false);
    glib::timeout_future(FADE_SETTLE).await;
    motion.set(Motion::ColumnFadingIn);
    column.show(true);
    glib::timeout_future(FADE_SETTLE).await;
    let (width, height) = (scene.window.width(), scene.window.height());
    for (narrowing, steps) in [(true, 1..=RESIZE_STEPS), (false, 1..=RESIZE_STEPS)] {
        motion.set(if narrowing {
            Motion::WindowNarrowing
        } else {
            Motion::WindowWidening
        });
        for step in steps {
            let narrowed = if narrowing { step } else { RESIZE_STEPS - step };
            scene
                .window
                .set_default_size(width - narrowed * RESIZE_STEP_PX, height);
            let _ = glib::future_with_timeout(RESIZE_FRAME_WAIT_MAX, next_paint(clock)).await;
        }
    }
    glib::timeout_future(RELEASE_SETTLE).await;
    clock.disconnect(painted);
    report_motion(&motion_log(&scene.log), &frames.borrow())
}

/// Resolves once `clock` finished painting its next frame.
async fn next_paint(clock: &gdk::FrameClock) {
    let (sender, painted) = tokio::sync::oneshot::channel();
    let sender = Cell::new(Some(sender));
    let handler = clock.connect_after_paint(move |_| {
        if let Some(sender) = sender.take() {
            let _ = sender.send(());
        }
    });
    let _ = painted.await;
    clock.disconnect(handler);
}

/// The motion check's log beside the drag's: `drag.tsv` gives `drag-motion.tsv`.
fn motion_log(log: &Path) -> PathBuf {
    let stem = log
        .file_stem()
        .map_or_else(|| "drag".into(), |stem| stem.to_string_lossy().into_owned());
    log.with_file_name(format!("{stem}-motion.tsv"))
}

/// Writes the motion check's frames to `log_path`, and checks that the window resized.
fn report_motion(log_path: &Path, frames: &[MotionFrame]) -> anyhow::Result<()> {
    let start_us = frames.first().map_or(0, |frame| frame.time_us);
    let mut log = String::from("time_ms\tmotion\tterminal_width_px\tterminal_trail\n");
    for frame in frames {
        #[expect(
            clippy::cast_precision_loss,
            reason = "a check's frame times are far within f64's exact range"
        )]
        let time_ms = (frame.time_us - start_us) as f64 / 1_000.0;
        let _ = writeln!(
            log,
            "{time_ms:.1}\t{:?}\t{}\t{}",
            frame.motion,
            frame
                .terminal_width_px
                .map_or_else(String::new, |width| width.to_string()),
            frame.terminal_trail,
        );
    }
    std::fs::write(log_path, log).with_context(|| format!("writing {}", log_path.display()))?;
    let count = |motion: Motion| frames.iter().filter(|frame| frame.motion == motion).count();
    let widths: Vec<u32> = frames
        .iter()
        .filter(|frame| frame.motion == Motion::WindowNarrowing)
        .filter_map(|frame| frame.terminal_width_px)
        .collect();
    let narrowed_px = widths
        .first()
        .zip(widths.iter().min())
        .map_or(0, |(first, narrowest)| first - narrowest);
    let lagging = frames
        .iter()
        .filter(|frame| frame.terminal_trail > 0)
        .count();
    eprintln!(
        "motion: {} frames fading the column out, {} fading it in, {} narrowing the window by {narrowed_px} px, {} widening it; {lagging} terminal frames lagging the window's geometry",
        count(Motion::ColumnFadingOut),
        count(Motion::ColumnFadingIn),
        count(Motion::WindowNarrowing),
        count(Motion::WindowWidening),
    );
    anyhow::ensure!(narrowed_px > 0, "the window did not narrow");
    Ok(())
}

/// Where the stage's origin lies in the window's surface.
fn stage_origin(scene: &DragScene) -> Option<(f64, f64)> {
    let (surface_x, surface_y) = scene.window.surface_transform();
    let origin = scene
        .stage
        .compute_point(&scene.window, &graphene::Point::new(0.0, 0.0))?;
    Some((
        f64::from(origin.x()) + surface_x,
        f64::from(origin.y()) + surface_y,
    ))
}

/// The stage's x at the window surface's point (`x`, `y`).
fn stage_point(
    window: &gtk4::ApplicationWindow,
    stage: &gtk4::Overlay,
    x: f64,
    y: f64,
) -> Option<f64> {
    let (surface_x, surface_y) = window.surface_transform();
    #[expect(
        clippy::cast_possible_truncation,
        reason = "graphene points are single precision"
    )]
    let point = graphene::Point::new((x - surface_x) as f32, (y - surface_y) as f32);
    window
        .compute_point(stage, &point)
        .map(|point| f64::from(point.x()))
}

/// The middle of the resize handle, the column's edge, in stage pixels.
fn edge_x(handle: &gtk4::Widget, stage: &gtk4::Overlay) -> Option<f64> {
    handle
        .compute_bounds(stage)
        .map(|bounds| f64::from(bounds.x() + bounds.width() / 2.0))
}

fn find_by_class(root: &gtk4::Widget, class: &str) -> Option<gtk4::Widget> {
    if root.has_css_class(class) {
        return Some(root.clone());
    }
    let mut child = root.first_child();
    while let Some(widget) = child {
        if let Some(found) = find_by_class(&widget, class) {
            return Some(found);
        }
        child = widget.next_sibling();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_drag_overshoots_both_limits_in_even_steps_and_ends_between_them() {
        let path = drag_path(
            400.0,
            WidthLimits {
                min: 200.0,
                max: 1040.0,
            },
        );
        assert_eq!(path.first(), Some(&403.0));
        let widest = path.iter().copied().fold(f64::MIN, f64::max);
        let narrowest = path.iter().copied().fold(f64::MAX, f64::min);
        assert_eq!(widest, 1203.0);
        assert_eq!(narrowest, 43.0);
        assert_eq!(path.last(), Some(&623.0));
        assert!(
            path.windows(2)
                .all(|pair| (pair[1] - pair[0]).abs() <= STEP_PX)
        );
    }
}
