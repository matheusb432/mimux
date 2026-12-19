//! The terminal's render thread, after Ghostty 1.4.0's renderer thread (`src/renderer/Thread.zig`):
//! one per [terminal surface](crate::terminal_surface), which owns everything drawing needs. It
//! starts with the surface, so its font and context are ready by the window's first frame, stops
//! when the surface's canvas unrealizes, and starts again when the canvas realizes again. It opens
//! the font at once while a helper thread creates its [context](context) on the display the main
//! thread hands it once GDK set up its own OpenGL, then makes that context current. It builds
//! the window's [font grid](drawing) on itself, since `FreeType`, fontconfig, and the shaper stay
//! on the thread that made them, and keeps each tab's cells, the renderer with its images, custom
//! shaders, and glass, and the cursor's [blink](cursor_blink), in an OpenGL [context](context) of
//! its own on GDK's EGL display, current on the thread for its life. The main thread keeps layout,
//! input, the input method, and the widgets.
//!
//! The main thread tells the thread what to draw through a [`RenderView`] it edits in place, and
//! the thread takes the newest view each time it wakes. It wakes on the view changing, on the
//! shown tab's terminal publishing a frame, on the main thread taking a frame, on the cursor's
//! blink, on an animated custom shader's [next frame](crate::shader_animation), on the canvas's
//! frame clock cycles while such a shader animates, and on the shader workshop's answers. Each
//! wake that changed what a frame shows draws while the canvas shows, [hands its GPU work
//! off](gpu_wait), puts the frame in the [single slot](exchange) the main thread takes it from, and
//! wakes the main thread to draw the canvas. The thread keeps at most one finished frame ahead of
//! the main thread: while the slot holds a frame the main thread has not taken, it holds its
//! changes back, unless the shown program's output waits and that frame shows none, and once the
//! main thread takes that frame it draws the newest state at once. A change of geometry draws at
//! once, replacing an untaken frame of an older geometry. When the geometry changes while the shown
//! terminal has a frame to rebuild, the thread first draws the new geometry with the cells it built
//! before, since the main thread may wait a bounded time for that frame, then takes the newest
//! view, drawing a geometry that changed meanwhile the same way first, and rebuilds the terminal's
//! frame, which replaces the first one if the main thread has not taken it; how soon such frames
//! come decides whether the main thread [waits for them](geometry_wait). A hidden canvas draws
//! nothing, and draws at once when shown again.
//!
//! The thread publishes the font's cell metrics after each font or scale change, which the main
//! thread lays terminals out with, and how its renderer stands. Stopping the thread frees its GPU
//! objects first; GTK keeps the frames it still holds.

mod context;
mod cursor_blink;
mod dmabuf;
mod drawing;
mod exchange;
mod frames;
mod geometry_wait;
mod gpu_wait;
mod view;

use std::{
    hash::Hash,
    sync::{
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

use tokio::sync::{Notify, watch};

pub(crate) use self::{
    context::GdkEglDisplay,
    exchange::{
        DrawnFrame, FontMetrics, FrameExchange, FrameOpacity, GeometryArrival, GeometryWaitOutcome,
        RenderStatus, RendererStart, TakenFrame,
    },
    frames::FrameHandoff,
    geometry_wait::{CycleWork, LATE_IN_A_ROW_TO_SKIP, SKIPPING_AFTER_LATE_MAX},
    view::{GeometryGeneration, PanesGlass, RenderView, ShownTab},
};
use self::{
    context::{ContextCreation, ContextStartError},
    cursor_blink::CursorBlink,
    drawing::{Cells, SurfaceDrawing},
    exchange::{PublishedFont, ShownOutput},
    frames::FrameTarget,
};
use crate::{
    frame_probe::{self, RenderStage},
    shader_animation::{CursorHops, FrameClockTicks, ShaderPacing},
};

/// Bounds the wait for a render thread to free its GPU objects and end.
const STOP_WAIT_MAX: Duration = Duration::from_secs(2);

/// What the main thread and the render thread share.
pub(crate) struct RenderLink<Id> {
    inbox: Mutex<Inbox<Id>>,
    /// Wakes the render thread once the view changed.
    wake: Notify,
    frames: FrameExchange<Id>,
    font: FontMetrics,
    status: Mutex<RenderStatus>,
    /// Wakes the main thread once a frame or a failure arrived.
    main_wake: watch::Sender<()>,
    /// The canvas's frame clock cycles, which pace an animated shader.
    clock_ticks: watch::Sender<FrameClockTicks>,
}

struct Inbox<Id> {
    view: RenderView<Id>,
    /// Counts the view's changes.
    revision: u64,
}

impl<Id: Copy> RenderLink<Id> {
    pub(crate) fn new(view: RenderView<Id>) -> Arc<Self> {
        Arc::new(Self {
            inbox: Mutex::new(Inbox { view, revision: 0 }),
            wake: Notify::new(),
            frames: FrameExchange::default(),
            font: FontMetrics::default(),
            status: Mutex::default(),
            main_wake: watch::Sender::new(()),
            clock_ticks: watch::Sender::new(FrameClockTicks::default()),
        })
    }

    fn inbox(&self) -> MutexGuard<'_, Inbox<Id>> {
        self.inbox.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Changes the view the render thread draws from and wakes it.
    pub(crate) fn update(&self, change: impl FnOnce(&mut RenderView<Id>)) {
        {
            let mut inbox = self.inbox();
            change(&mut inbox.view);
            inbox.revision = inbox.revision.wrapping_add(1);
        }
        self.wake.notify_one();
    }

    /// Reads the view as the main thread last left it.
    pub(crate) fn read<R>(&self, read: impl FnOnce(&RenderView<Id>) -> R) -> R {
        read(&self.inbox().view)
    }

    /// A copy of the view and its revision.
    fn view_now(&self) -> (RenderView<Id>, u64) {
        let inbox = self.inbox();
        (inbox.view.clone(), inbox.revision)
    }

    /// A copy of the view when it changed since `revision`, which then becomes its revision.
    fn take_view(&self, revision: &mut u64) -> Option<RenderView<Id>> {
        let inbox = self.inbox();
        (inbox.revision != *revision).then(|| {
            *revision = inbox.revision;
            inbox.view.clone()
        })
    }

    pub(crate) const fn frames(&self) -> &FrameExchange<Id> {
        &self.frames
    }

    pub(crate) const fn font(&self) -> &FontMetrics {
        &self.font
    }

    fn status_mut(&self) -> MutexGuard<'_, RenderStatus> {
        self.status.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// How the renderer stands.
    pub(crate) fn status(&self) -> RenderStatus {
        self.status_mut().clone()
    }

    /// Takes the reason the renderer cannot draw, once a render thread reported one.
    pub(crate) fn take_failure(&self) -> Option<String> {
        self.status_mut().failure.take()
    }

    /// Changes each time a frame or a failure arrives for the main thread.
    pub(crate) fn main_wakes(&self) -> watch::Receiver<()> {
        self.main_wake.subscribe()
    }

    /// Tells the render thread that a cycle of the canvas's frame clock began at `started` and
    /// ended.
    pub(crate) fn frame_clock_cycled(&self, started: Instant) {
        self.clock_ticks
            .send_modify(|ticks| ticks.cycle_started(started));
    }

    fn report_failure(&self, failure: String) {
        eprintln!("{failure}");
        self.status_mut().failure = Some(failure);
        self.main_wake.send_replace(());
    }
}

/// Asks a render thread to stop, and says when it ended.
#[derive(Default)]
struct StopSignal {
    requested: AtomicBool,
    wake: Notify,
    ended: Mutex<bool>,
    ended_changed: Condvar,
}

impl StopSignal {
    fn requested(&self) -> bool {
        self.requested.load(Ordering::Acquire)
    }

    fn mark_ended(&self) {
        *self.ended.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.ended_changed.notify_all();
    }

    /// Whether the thread ended within `wait_max`.
    fn wait_ended(&self, wait_max: Duration) -> bool {
        let ended = self.ended.lock().unwrap_or_else(PoisonError::into_inner);
        let (ended, _) = self
            .ended_changed
            .wait_timeout_while(ended, wait_max, |ended| !*ended)
            .unwrap_or_else(PoisonError::into_inner);
        *ended
    }
}

/// The display a render thread draws on: GDK's EGL display, or `None` for Mesa's surfaceless one.
#[derive(Debug)]
enum ThreadDisplay {
    /// The thread waits for the main thread to hand it one.
    Awaited(mpsc::Sender<Option<GdkEglDisplay>>),
    Handed(Option<GdkEglDisplay>),
}

/// A running render thread.
pub(crate) struct RenderThread {
    stop: Arc<StopSignal>,
    thread: JoinHandle<()>,
    display: ThreadDisplay,
}

impl RenderThread {
    /// Starts a render thread drawing what `link`'s view asks, which opens the font at once and
    /// draws once [`Self::draw_on`] hands it a display.
    pub(crate) fn start<Id: Copy + Eq + Hash + Send + Sync + 'static>(
        link: &Arc<RenderLink<Id>>,
    ) -> std::io::Result<Self> {
        let stop = Arc::new(StopSignal::default());
        let (display, displays) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("mimux-gui-render".to_owned())
            .spawn({
                let link = Arc::clone(link);
                let stop = Arc::clone(&stop);
                move || run(&link, ContextCreation::start(displays), &stop)
            })?;
        Ok(Self {
            stop,
            thread,
            display: ThreadDisplay::Awaited(display),
        })
    }

    /// Hands the thread `display`, GDK's EGL display or `None` for Mesa's surfaceless one, unless
    /// it was handed one before; whether the thread draws on `display`.
    pub(crate) fn draw_on(&mut self, display: Option<GdkEglDisplay>) -> bool {
        match &self.display {
            ThreadDisplay::Awaited(sender) => {
                // A thread that no longer waits for it reports its own failure.
                let _ = sender.send(display);
                self.display = ThreadDisplay::Handed(display);
                true
            }
            ThreadDisplay::Handed(handed) => *handed == display,
        }
    }

    /// Asks the thread to free its GPU objects and end, and waits a bounded time for it; a thread
    /// that outlasts the wait ends on its own.
    pub(crate) fn stop(self) {
        let Self {
            stop,
            thread,
            display,
        } = self;
        stop.requested.store(true, Ordering::Release);
        stop.wake.notify_one();
        // A thread still waiting for a display stops waiting.
        drop(display);
        if stop.wait_ended(STOP_WAIT_MAX) {
            if thread.join().is_err() {
                eprintln!("the terminal's render thread panicked");
            }
        } else {
            eprintln!(
                "the terminal's render thread did not stop within {STOP_WAIT_MAX:?}, so it ends on its own"
            );
        }
    }
}

fn run<Id: Copy + Eq + Hash>(
    link: &Arc<RenderLink<Id>>,
    context: ContextCreation,
    stop: &StopSignal,
) {
    match tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
    {
        Ok(runtime) => runtime.block_on(async {
            let mut renderer = SurfaceRenderer::start(Arc::clone(link), context);
            renderer.run(stop).await;
            renderer.shut_down();
        }),
        Err(error) => {
            // Layouts stop waiting for a font the thread never opens.
            link.font.publish(PublishedFont {
                cell: None,
                revision: link.read(|view| view.font.revision),
            });
            link.report_failure(format!(
                "the terminal's render thread has no timers, so it draws nothing: {error}"
            ));
        }
    }
    stop.mark_ended();
}

/// What woke the render thread.
enum Wake {
    /// The view changed, or a stop was asked.
    Asked,
    /// The shown tab's terminal published a frame; `false` once it stopped publishing.
    FramePublished(bool),
    /// The main thread took the frame the thread held a draw back for.
    FrameTaken,
    /// A cycle of the canvas's frame clock ended, while an animated shader follows them.
    ClockCycled,
    Timer,
    WorkshopAnswered,
}

/// The render thread's state.
struct SurfaceRenderer<Id> {
    link: Arc<RenderLink<Id>>,
    view: RenderView<Id>,
    revision: u64,
    drawing: SurfaceDrawing<Id>,
    /// Present while the thread has a context to draw in.
    target: Option<FrameTarget>,
    blink: CursorBlink,
    shader: ShaderPacing,
    hops: CursorHops,
    /// The shown tab and its terminal's frame updates.
    updates: Option<(Id, watch::Receiver<()>)>,
    clock_ticks: watch::Receiver<FrameClockTicks>,
    /// Whether something changed what a frame shows since the last one drawn.
    dirty: bool,
    /// The geometry of the last frame published.
    drawn_generation: GeometryGeneration,
    /// Whether the frame slot says the thread draws now.
    drawing_said: bool,
}

impl<Id: Copy + Eq + Hash> SurfaceRenderer<Id> {
    /// Opens the font, publishes its metrics, and starts the renderer in the context `context`
    /// creates meanwhile.
    fn start(link: Arc<RenderLink<Id>>, context: ContextCreation) -> Self {
        let (view, revision) = link.view_now();
        let drawing = SurfaceDrawing::new(&view);
        link.font.publish(PublishedFont {
            cell: drawing.cell(),
            revision: view.font.revision,
        });
        let updates = view
            .shown
            .as_ref()
            .map(|shown| (shown.id, shown.updates.clone()));
        let now = Instant::now();
        let mut blink = CursorBlink::default();
        blink.set_focused(view.focused, now);
        let mut hops = CursorHops::default();
        hops.set_hopping(view.cursor_motion.is_some(), now);
        let clock_ticks = link.clock_ticks.subscribe();
        let mut renderer = Self {
            link,
            view,
            revision,
            drawing,
            target: None,
            blink,
            shader: ShaderPacing::new(),
            hops,
            updates,
            clock_ticks,
            dirty: true,
            drawn_generation: GeometryGeneration::default(),
            drawing_said: false,
        };
        renderer.start_gpu(context);
        renderer
    }

    fn start_gpu(&mut self, context: ContextCreation) {
        let context = match context.finish() {
            Ok(context) => context,
            // The thread stops before it drew anything.
            Err(ContextStartError::NoDisplay) => return,
            Err(error) => {
                self.link.report_failure(format!(
                    "the terminal has no OpenGL context, so it draws nothing: {error}"
                ));
                return;
            }
        };
        let target = match FrameTarget::new(context, self.view.handoff) {
            Ok(target) => target,
            Err(reason) => {
                self.link.report_failure(format!(
                    "the terminal has no OpenGL context, so it draws nothing: {reason}"
                ));
                return;
            }
        };
        match self.drawing.start_gpu(target.load_gl(), &self.view) {
            Ok(start) => {
                let mut status = self.link.status_mut();
                status.renderer_start.get_or_insert(start);
                status.handoff = Some(target.handoff());
                status.draws_glass = Some(self.drawing.draws_glass());
                drop(status);
                self.target = Some(target);
            }
            Err(error) => {
                target.destroy();
                self.link.report_failure(format!(
                    "the terminal renderer did not start, so it draws nothing: {error}"
                ));
            }
        }
    }

    /// Draws as the view, the shown terminal, and the timers ask, until a stop is asked.
    async fn run(&mut self, stop: &StopSignal) {
        while !stop.requested() {
            self.say_drawing();
            let wake = self.wait(stop).await;
            let now = Instant::now();
            match wake {
                Wake::FramePublished(true) => {
                    let cursor_shown = self.blink.output_arrived(now);
                    let undrawn = self
                        .view
                        .shown
                        .as_ref()
                        .is_some_and(|shown| shown.slot.undrawn());
                    self.dirty |= cursor_shown || undrawn;
                }
                Wake::FramePublished(false) => self.updates = None,
                Wake::WorkshopAnswered => self.dirty = true,
                Wake::Asked | Wake::FrameTaken | Wake::ClockCycled | Wake::Timer => {}
            }
            if stop.requested() {
                return;
            }
            if let Some(target) = &mut self.target
                && target.release_if_idle(now)
            {
                self.drawing.release_frame_textures();
            }
            self.take_view(now);
            if self.view.visible {
                self.dirty |= self.blink.advance(now);
                self.dirty |= self.shader.take_due(now);
                self.dirty |= matches!(wake, Wake::ClockCycled)
                    && self.shader.take_due_next_cycle(
                        *self.clock_ticks.borrow(),
                        self.view.refresh_millihertz,
                        now,
                    );
                self.dirty |= self.hops.take_due(now);
            }
            if self.dirty && self.can_draw() {
                self.draw_changes();
            }
        }
    }

    /// Waits for the next thing that may change what a frame shows.
    async fn wait(&mut self, stop: &StopSignal) -> Wake {
        let timer = self.next_timer();
        let awaiting = self.drawing.links().awaiting();
        let follows_cycles = self.view.visible && self.shader.follows_cycles();
        let Self {
            link,
            updates,
            clock_ticks,
            drawing,
            ..
        } = self;
        tokio::select! {
            () = stop.wake.notified() => Wake::Asked,
            () = link.wake.notified() => Wake::Asked,
            () = link.frames.taken() => Wake::FrameTaken,
            published = next_update(updates) => Wake::FramePublished(published),
            Ok(()) = clock_ticks.changed(), if follows_cycles => Wake::ClockCycled,
            () = sleep_until(timer) => Wake::Timer,
            () = drawing.links().hear_answer(), if awaiting => Wake::WorkshopAnswered,
        }
    }

    /// Idle textures expire even while the canvas is hidden.
    fn next_timer(&self) -> Option<Instant> {
        let idle = self.target.as_ref().and_then(FrameTarget::idle_deadline);
        if !self.view.visible {
            return idle;
        }
        [
            idle,
            self.blink.wake(),
            self.shader.wake(),
            self.hops.wake(),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    /// Draws what changed, a new geometry first when it waits on the shown terminal's cells,
    /// unless the frame slot [holds it back](FrameExchange::holds_back).
    fn draw_changes(&mut self) {
        let output = if self
            .view
            .shown
            .as_ref()
            .is_some_and(|shown| shown.slot.undrawn())
        {
            ShownOutput::Undrawn
        } else {
            ShownOutput::Drawn
        };
        if self.link.frames.holds_back(self.view.generation, output) {
            return;
        }
        if self.geometry_waits_on_cells() {
            self.draw(Cells::Reused);
            // The main thread may have moved to another geometry while that frame drew, which it
            // then waits for instead.
            self.take_view(Instant::now());
            if !self.can_draw() {
                return;
            }
            if self.geometry_waits_on_cells() {
                self.draw(Cells::Reused);
            }
        }
        self.draw(Cells::Rebuilt);
    }

    /// Whether the main thread waits for a frame of a new geometry while the shown terminal has a
    /// frame to rebuild, which a frame of the cells built before shows sooner.
    fn geometry_waits_on_cells(&self) -> bool {
        self.view.generation > self.drawn_generation
            && self.drawing.reuses_cells(&self.view)
            && self
                .view
                .shown
                .as_ref()
                .is_some_and(|shown| shown.slot.undrawn())
    }

    fn can_draw(&self) -> bool {
        self.target.is_some() && self.view.visible && self.view.pixels.is_some()
    }

    /// Tells the frame slot whether the thread draws now, when that changed.
    fn say_drawing(&mut self) {
        let drawing = self.can_draw();
        if drawing != self.drawing_said {
            self.drawing_said = drawing;
            self.link.frames.set_drawing(drawing);
        }
    }

    /// Takes the newest view, when it changed.
    fn take_view(&mut self, now: Instant) {
        let Some(view) = self.link.take_view(&mut self.revision) else {
            return;
        };
        self.blink.set_focused(view.focused, now);
        self.hops.set_hopping(view.cursor_motion.is_some(), now);
        if self.drawing.follow(&view) {
            self.link.font.publish(PublishedFont {
                cell: self.drawing.cell(),
                revision: view.font.revision,
            });
        }
        if view.handoff == FrameHandoff::Readback
            && let Some(target) = self.target.as_mut()
            && target.handoff() == FrameHandoff::Dmabuf
        {
            target.read_back_from_now_on();
            self.link.status_mut().handoff = Some(FrameHandoff::Readback);
        }
        let shown = view.shown.as_ref().map(|shown| shown.id);
        if self.updates.as_ref().map(|(id, _)| *id) != shown {
            self.updates = view
                .shown
                .as_ref()
                .map(|shown| (shown.id, shown.updates.clone()));
        }
        self.view = view;
        self.dirty = true;
        self.say_drawing();
    }

    /// Draws a frame of the view with `cells`, hands it to the frame slot, and wakes the main
    /// thread.
    fn draw(&mut self, cells: Cells) {
        let (Some(target), Some(pixels)) = (self.target.as_mut(), self.view.pixels) else {
            return;
        };
        let probe = self.view.probe.clone();
        let probe = probe.as_deref();
        frame_probe::mark_render(probe, target.gl(), RenderStage::Started);
        self.dirty = false;
        let Some(texture) = target.bind(pixels) else {
            // Nothing was drawn, so the change waits for the next wake.
            self.dirty = true;
            return;
        };
        frame_probe::mark_render(probe, target.gl(), RenderStage::TargetBound);
        let animates = self.drawing.shader_animates(&self.view);
        let drawn = self.drawing.render(
            &self.view,
            pixels,
            (self.blink.view(), cells, self.shader.clock(animates)),
            probe,
        );
        let now = Instant::now();
        self.blink.set_blinking(drawn.cursor_blinks, now);
        self.shader.frame_drawn(
            (
                self.drawing.shader_animates(&self.view),
                drawn.shader_output,
            ),
            (
                self.view.config.ghostty.custom_shader_fps,
                self.view.shader_power,
            ),
            self.view.refresh_millihertz,
            *self.clock_ticks.borrow(),
            now,
        );
        frame_probe::mark_render(probe, target.gl(), RenderStage::Rendered);
        let finished = target.finish(texture);
        frame_probe::mark_render(probe, target.gl(), RenderStage::Finished);
        let Some(frame) = finished else {
            self.dirty = true;
            return;
        };
        {
            let mut status = self.link.status_mut();
            status.cursor = drawn.cursor;
            status.shared_cell = drawn.shared_cell;
            status.handoff = Some(target.handoff());
            status.draws_glass = Some(self.drawing.draws_glass());
        }
        let geometry_latency = (self.view.generation > self.drawn_generation)
            .then(|| self.view.generation_changed.elapsed());
        self.drawn_generation = self.view.generation;
        let published = self.link.frames.publish(
            DrawnFrame {
                pixels: frame,
                generation: self.view.generation,
                output_of: drawn.output_of,
                output_sequence: drawn.output_sequence,
                opacity: FrameOpacity::from_background_opacity(
                    self.view.config.ghostty.background_opacity,
                ),
            },
            geometry_latency,
        );
        drop(published.replaced);
        self.link.main_wake.send_replace(());
        if let Some(arrival) = published.arrival {
            frame_probe::mark_arrival(probe, arrival);
        }
        frame_probe::mark_output_drawn(probe, drawn.output_sequence);
        frame_probe::mark_render(probe, target.gl(), RenderStage::Published);
    }

    /// Frees the GPU objects and the context; a frame nobody took returns to the pool first.
    fn shut_down(mut self) {
        drop(self.link.frames.clear());
        self.drawing.stop_gpu();
        if let Some(target) = self.target.take() {
            target.destroy();
        }
    }
}

/// Waits for the shown terminal's next frame; `false` once it stopped publishing, and never
/// without a shown terminal.
async fn next_update<Id>(updates: &mut Option<(Id, watch::Receiver<()>)>) -> bool {
    match updates {
        Some((_, updates)) => updates.changed().await.is_ok(),
        None => std::future::pending().await,
    }
}

/// Sleeps until `wake`, or forever without one.
async fn sleep_until(wake: Option<Instant>) {
    match wake {
        Some(wake) => tokio::time::sleep_until(wake.into()).await,
        None => std::future::pending().await,
    }
}
