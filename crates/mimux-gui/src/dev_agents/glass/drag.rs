//! `--drag-log` for the glass scenes: drags the column's edge with xdotool on the scene's private
//! X display, as a person drags it: out past the widest the column may grow, back in past its
//! narrowest, and out again before letting go. Each drawn frame goes to the log: the pointer and
//! the column's edge in stage pixels, where the pointer holds the edge, the pointer events the
//! frame took, and how long its layout and paint took. The scene fails when a frame's edge strays
//! from where the pointer holds it, or the grid reflows other than once, as the drag ends.
//!
//! The pointer reaches the display at the stage's pixels times the window's scale, which holds
//! while the window is the display's only one, at its origin, as on `xvfb-run` without a window
//! manager.

use std::{
    cell::{Cell, RefCell},
    ffi::OsString,
    fmt::Write as _,
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, Instant},
};

use anyhow::Context as _;
use gtk4::{gdk, gio, glib, graphene, prelude::*};

/// How far the pointer moves between two of its events, in stage pixels.
const STEP_PX: f64 = 5.0;
/// The time between two pointer events, about a 125 Hz mouse's.
const STEP_INTERVAL: Duration = Duration::from_millis(8);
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

/// Drags the column's edge and checks what the window drew meanwhile, once the drag ended and
/// the window settled.
pub(super) async fn run(scene: DragScene) -> anyhow::Result<()> {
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
    let trail = Rc::new(RefCell::new(PointerTrail::default()));
    follow_pointer(&scene, &handle, &trail);
    let frames = Rc::new(RefCell::new(Vec::new()));
    let signals = record_frames(&clock, &scene, &handle, &trail, &frames);
    let arguments = xdotool_arguments(
        &drag_path(edge_x, limits),
        f64::from(scene.stage.height()) / 2.0,
        origin,
        f64::from(scene.window.scale_factor()),
    );
    let dragged = async {
        gio::Subprocess::newv(
            &arguments
                .iter()
                .map(OsString::as_os_str)
                .collect::<Vec<_>>(),
            gio::SubprocessFlags::NONE,
        )?
        .wait_check_future()
        .await
    }
    .await
    .context("dragging with xdotool");
    glib::timeout_future(RELEASE_SETTLE).await;
    for signal in signals {
        clock.disconnect(signal);
    }
    dragged?;
    let press = trail
        .borrow()
        .press
        .context("the drag's press did not reach the window")?;
    report(&scene.log, &frames.borrow(), press, limits)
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

/// The xdotool command that presses at `path`'s first point, moves through the rest, and lets
/// go, all at `pointer_y`; the stage lies at `origin` in the window, at `scale` display pixels to
/// a stage pixel.
fn xdotool_arguments(
    path: &[f64],
    pointer_y: f64,
    origin: (f64, f64),
    scale: f64,
) -> Vec<OsString> {
    let (origin_x, origin_y) = origin;
    let y = ((origin_y + pointer_y) * scale).round();
    let display_x = |x: f64| ((origin_x + x) * scale).round();
    let mut arguments: Vec<String> = vec!["xdotool".into()];
    let mut points = path.iter();
    if let Some(&first) = points.next() {
        arguments.extend([
            "mousemove".into(),
            display_x(first).to_string(),
            y.to_string(),
            "sleep".into(),
            "0.1".into(),
            "mousedown".into(),
            "1".into(),
        ]);
    }
    let interval = format!("{:.3}", STEP_INTERVAL.as_secs_f64());
    for &x in points {
        arguments.extend([
            "sleep".into(),
            interval.clone(),
            "mousemove".into(),
            display_x(x).to_string(),
            y.to_string(),
        ]);
    }
    arguments.extend(["sleep".into(), "0.1".into(), "mouseup".into(), "1".into()]);
    arguments.into_iter().map(OsString::from).collect()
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
             the pointer's hold, {} frames moving against it; per frame {:.2} pointer events, \
             {:.2} ms layout (max {:.2} ms), {:.2} ms paint; grid reflows: {} while held, {} by \
             the end",
            self.frames,
            f64::from(self.frames) / held_s.max(f64::EPSILON),
            self.deviation_max_px,
            self.backtracks,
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
        "time_ms\tpointer_x\tpressed\tedge_x\theld_at_x\tdeviation_px\tevents\tlayout_ms\tpaint_ms\treflows\n",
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
            "{time_ms:.1}\t{}\t{}\t{:.1}\t{}\t{}\t{}\t{:.2}\t{:.2}\t{}",
            optional(frame.pointer_x),
            u8::from(frame.pressed),
            frame.edge_x,
            optional(held),
            optional(held.map(|held| frame.edge_x - held)),
            frame.events,
            frame.layout.as_secs_f64() * 1_000.0,
            frame.paint.as_secs_f64() * 1_000.0,
            frame.reflows,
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
