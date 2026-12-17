//! What the render thread hands the main thread: the newest drawn frame, the font's cell metrics,
//! and how its renderer stands.
//!
//! Frames pass through a single slot, after Ghostty 1.4.0's `LatestFrame` in
//! `src/renderer/generic.zig`. The render thread keeps at most one finished frame ahead of the
//! main thread: while the slot holds a frame the main thread has not taken, it holds back its next
//! draw, and the main thread taking the frame wakes it. A frame of a newer geometry replaces an
//! untaken one, and so does a frame with the shown program's output when the untaken one shows
//! none, as one a custom shader or the cursor's blink drew; the replaced frame's buffer goes
//! straight back to the render thread's pool. The main thread takes
//! the newest frame in the canvas's snapshot, waiting a bounded time for one of the geometry its
//! widgets show while [such frames come in time](super::geometry_wait), and learns how that wait
//! went as a [`GeometryWaitOutcome`].

use std::{
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use gtk4::{gdk, glib, prelude::*};
use mimux_gui::tab_terminal::OutputSequence;
use mimux_models::ghostty::config::BackgroundOpacity;
use mimux_terminal_engine::CellPixelSize;
use mimux_terminal_renderer::font::ContentScale;
use tokio::sync::Notify;

use super::{
    dmabuf::Dmabuf,
    frames::FrameHandoff,
    geometry_wait::GeometryWait,
    view::{FontRevision, GeometryGeneration},
};

/// A frame the render thread finished drawing, with the generation of the geometry it drew.
pub(crate) struct DrawnFrame<Id> {
    pub(crate) pixels: FramePixels,
    pub(crate) generation: GeometryGeneration,
    /// The shown tab, when the frame shows its program's output.
    pub(crate) output_of: Option<Id>,
    /// The program's output the frame shows.
    pub(crate) output_sequence: OutputSequence,
    pub(crate) opacity: FrameOpacity,
}

/// Whether a frame covers what lies beneath it, which lets GTK draw it without blending.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum FrameOpacity {
    Opaque,
    Translucent,
}

impl FrameOpacity {
    /// A frame is opaque at a `background-opacity` of 1, where Ghostty ignores the alpha custom
    /// shaders write.
    pub(crate) fn from_background_opacity(opacity: BackgroundOpacity) -> Self {
        if opacity == BackgroundOpacity::OPAQUE {
            Self::Opaque
        } else {
            Self::Translucent
        }
    }
}

/// A frame the main thread took, or none, and how its wait for the geometry it asked for went.
pub(crate) struct TakenFrame<Id> {
    /// `None` when the newest frame was taken before.
    pub(crate) frame: Option<DrawnFrame<Id>>,
    pub(crate) wait: GeometryWaitOutcome,
}

/// How a snapshot's wait for a frame of the geometry it asked for went.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) enum GeometryWaitOutcome {
    /// The render thread had drawn that geometry before the snapshot asked, so it did not wait.
    Unchanged,
    /// A frame of that geometry came while the snapshot waited.
    InTime,
    /// No frame of that geometry came by `deadline`, the end of the snapshot's wait.
    TimedOut { deadline: Instant },
    /// The snapshot did not wait, since recent frames of new geometries came late.
    Skipped,
    /// The render thread draws nothing now, so the snapshot did not wait or stopped waiting.
    NotDrawing,
}

/// The render thread publishing the first frame of a new geometry, as the geometry wait followed
/// it.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) struct GeometryArrival {
    pub(crate) generation: GeometryGeneration,
    /// How long after the main thread changed the geometry the frame came.
    pub(crate) latency: Duration,
    /// How long the main thread's last snapshot could wait for a frame before its cycle overran
    /// the refresh.
    pub(crate) budget: Duration,
    /// Whether this frame stopped snapshots waiting for frames of new geometries.
    pub(crate) stopped_the_wait: bool,
}

/// Whether the shown terminal has output that no drawn frame shows yet.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ShownOutput {
    Undrawn,
    Drawn,
}

/// A frame put in the slot: the frame it replaced, which nobody took, and how the geometry wait
/// followed it.
pub(super) struct Published<Id> {
    pub(super) replaced: Option<DrawnFrame<Id>>,
    /// Present when the frame is the first of a new geometry.
    pub(super) arrival: Option<GeometryArrival>,
}

/// A frame's pixels, rows from the bottom up as GL draws them.
pub(crate) enum FramePixels {
    /// A pooled texture's DMABUF, which returns to the pool once its lease drops.
    Dmabuf {
        dmabuf: Arc<Dmabuf>,
        width: u32,
        height: u32,
        lease: PoolLease,
    },
    /// Premultiplied RGBA8 read back into memory, rows packed to four bytes a pixel.
    Memory {
        width: u32,
        height: u32,
        bytes: Vec<u8>,
    },
}

impl FramePixels {
    /// The texture GTK shows of the frame, built on the main thread; the reason when GTK did not
    /// take the frame's DMABUF.
    pub(crate) fn into_texture(
        self,
        display: &gdk::Display,
        opacity: FrameOpacity,
    ) -> Result<gdk::Texture, String> {
        match self {
            Self::Dmabuf {
                dmabuf,
                width,
                height,
                lease,
            } => {
                // SAFETY: the release function holds the DMABUF until GTK releases the texture.
                let builder = unsafe { dmabuf.builder(display, width, height, opacity) };
                let held = Arc::clone(&dmabuf);
                // SAFETY: the builder describes the DMABUF exported from the pooled texture, which
                // the lease keeps out of drawing until the release function drops it.
                let built = unsafe { builder.build_with_release_func(move || drop((held, lease))) };
                built.map_err(|error| {
                    format!(
                        "GTK did not take a DMABUF in {}: {error}",
                        dmabuf.describe()
                    )
                })
            }
            Self::Memory {
                width,
                height,
                bytes,
            } => {
                let too_large = || format!("a {width}x{height} frame is too large for GTK");
                let row_bytes = usize::try_from(width)
                    .ok()
                    .and_then(|width| width.checked_mul(4))
                    .ok_or_else(too_large)?;
                let width = i32::try_from(width).map_err(|_| too_large())?;
                let height = i32::try_from(height).map_err(|_| too_large())?;
                Ok(gdk::MemoryTexture::new(
                    width,
                    height,
                    gdk::MemoryFormat::R8g8b8a8Premultiplied,
                    &glib::Bytes::from_owned(bytes),
                    row_bytes,
                )
                .upcast())
            }
        }
    }
}

/// Holds a pooled texture out of drawing; dropping it hands the texture back to its pool, which
/// may then draw into it again.
pub(crate) struct PoolLease {
    texture: glow::Texture,
    released: Arc<Mutex<Vec<glow::Texture>>>,
}

impl PoolLease {
    pub(super) const fn new(
        texture: glow::Texture,
        released: Arc<Mutex<Vec<glow::Texture>>>,
    ) -> Self {
        Self { texture, released }
    }
}

impl Drop for PoolLease {
    fn drop(&mut self) {
        self.released
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(self.texture);
    }
}

/// The single slot frames pass through.
pub(crate) struct FrameExchange<Id> {
    slot: Mutex<FrameSlotState<Id>>,
    published: Condvar,
    /// Wakes the render thread once the main thread took the frame it held a draw back for.
    taken: Notify,
}

struct FrameSlotState<Id> {
    latest: Option<DrawnFrame<Id>>,
    /// The generation of the newest frame drawn, whether taken or not.
    drawn: GeometryGeneration,
    /// Whether the render thread draws now; the main thread waits for no frame otherwise.
    drawing: bool,
    /// Whether the render thread holds back a draw until the main thread takes `latest`.
    held: bool,
    geometry_wait: GeometryWait,
    /// How long the main thread's last snapshot could wait for a frame before its cycle overran
    /// the refresh.
    wait_budget: Duration,
}

impl<Id> Default for FrameExchange<Id> {
    fn default() -> Self {
        Self {
            slot: Mutex::new(FrameSlotState {
                latest: None,
                drawn: GeometryGeneration::default(),
                drawing: false,
                held: false,
                geometry_wait: GeometryWait::default(),
                wait_budget: Duration::MAX,
            }),
            published: Condvar::new(),
            taken: Notify::new(),
        }
    }
}

impl<Id> FrameExchange<Id> {
    fn lock(&self) -> MutexGuard<'_, FrameSlotState<Id>> {
        self.slot.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Puts `frame` in the slot; `geometry_latency` is how long after the main thread changed the
    /// geometry it came, when it is the first frame of a new geometry.
    pub(super) fn publish(
        &self,
        frame: DrawnFrame<Id>,
        geometry_latency: Option<Duration>,
    ) -> Published<Id> {
        let published = {
            let mut slot = self.lock();
            let arrival = geometry_latency.map(|latency| {
                let budget = slot.wait_budget;
                let stopped_the_wait =
                    slot.geometry_wait
                        .frame_arrived(latency, budget, Instant::now());
                GeometryArrival {
                    generation: frame.generation,
                    latency,
                    budget,
                    stopped_the_wait,
                }
            });
            slot.drawn = slot.drawn.max(frame.generation);
            Published {
                replaced: slot.latest.replace(frame),
                arrival,
            }
        };
        self.published.notify_all();
        published
    }

    /// Says whether the render thread draws frames now; a main thread waiting for one stops
    /// waiting once it does not. Frames drawn before a stop say nothing about how soon frames
    /// come after it.
    pub(super) fn set_drawing(&self, drawing: bool) {
        let mut slot = self.lock();
        slot.drawing = drawing;
        if !drawing {
            slot.geometry_wait = GeometryWait::default();
        }
        drop(slot);
        self.published.notify_all();
    }

    /// Whether the render thread holds back its next draw, drawn at `generation` with `output`:
    /// while the slot holds a frame of that geometry or a newer one that the main thread has not
    /// taken, unless output waits and that frame shows none, so the output shows a refresh sooner.
    /// A frame showing output is held, so output arriving faster than the refresh draws once a
    /// snapshot. The main thread taking a held frame then wakes [`Self::taken`].
    pub(super) fn holds_back(&self, generation: GeometryGeneration, output: ShownOutput) -> bool {
        let mut slot = self.lock();
        let held = slot.latest.as_ref().is_some_and(|frame| {
            frame.generation >= generation
                && !(output == ShownOutput::Undrawn && frame.output_of.is_none())
        });
        slot.held = held;
        held
    }

    /// Resolves once the main thread took a frame the render thread held a draw back for.
    pub(super) async fn taken(&self) {
        self.taken.notified().await;
    }

    /// Empties the slot, as when the render thread stops.
    pub(super) fn clear(&self) -> Option<DrawnFrame<Id>> {
        let mut slot = self.lock();
        slot.drawing = false;
        slot.held = false;
        slot.latest.take()
    }

    /// The generation of the newest frame drawn.
    pub(crate) fn drawn(&self) -> GeometryGeneration {
        self.lock().drawn
    }

    /// Whether the slot holds a frame nobody took.
    pub(crate) fn holds_frame(&self) -> bool {
        self.lock().latest.is_some()
    }

    /// Takes the newest frame, first waiting at most `wait_max` while the render thread draws
    /// and has drawn no frame of the `wanted` generation, unless recent frames of new geometries
    /// came later than `wait_budget`, the time the snapshot's cycle leaves for waiting. Taking a
    /// frame wakes a render thread that held a draw back for it.
    pub(crate) fn take(
        &self,
        wanted: GeometryGeneration,
        wait_max: Duration,
        wait_budget: Duration,
    ) -> TakenFrame<Id> {
        let (mut slot, wait) = self.wait_for_geometry(wanted, wait_max, wait_budget);
        let frame = slot.latest.take();
        let wake = frame.is_some() && std::mem::take(&mut slot.held);
        drop(slot);
        if wake {
            self.taken.notify_one();
        }
        TakenFrame { frame, wait }
    }

    /// Locks the slot once the render thread has drawn a frame of `wanted`, stopped drawing, or
    /// `wait_max` passed, or at once while frames of new geometries come later than
    /// `wait_budget`; how the wait went.
    fn wait_for_geometry(
        &self,
        wanted: GeometryGeneration,
        wait_max: Duration,
        wait_budget: Duration,
    ) -> (MutexGuard<'_, FrameSlotState<Id>>, GeometryWaitOutcome) {
        let now = Instant::now();
        let deadline = now + wait_max;
        let mut slot = self.lock();
        slot.wait_budget = wait_budget;
        if slot.drawn >= wanted {
            return (slot, GeometryWaitOutcome::Unchanged);
        }
        if !slot.drawing {
            return (slot, GeometryWaitOutcome::NotDrawing);
        }
        if !slot.geometry_wait.waits(now) {
            return (slot, GeometryWaitOutcome::Skipped);
        }
        loop {
            if slot.drawn >= wanted {
                return (slot, GeometryWaitOutcome::InTime);
            }
            if !slot.drawing {
                return (slot, GeometryWaitOutcome::NotDrawing);
            }
            let now = Instant::now();
            if now >= deadline {
                return (slot, GeometryWaitOutcome::TimedOut { deadline });
            }
            slot = self
                .published
                .wait_timeout(slot, deadline - now)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
}

/// The font's cell as the render thread last measured it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PublishedFont {
    /// The cell and the scale it was measured at; `None` when the configured fonts did not load.
    pub(crate) cell: Option<(CellPixelSize, ContentScale)>,
    /// The newest font request the measurement follows.
    pub(crate) revision: FontRevision,
}

/// The render thread's font metrics, which it publishes after each font or scale change.
#[derive(Default)]
pub(crate) struct FontMetrics {
    published: Mutex<Option<PublishedFont>>,
    changed: Condvar,
}

impl FontMetrics {
    fn lock(&self) -> MutexGuard<'_, Option<PublishedFont>> {
        self.published
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn publish(&self, font: PublishedFont) {
        *self.lock() = Some(font);
        self.changed.notify_all();
    }

    /// The newest metrics; `None` before the render thread published any.
    pub(crate) fn get(&self) -> Option<PublishedFont> {
        *self.lock()
    }

    /// The metrics once they follow `revision`, waiting at most `wait_max` for them; the newest
    /// metrics when the wait ends first.
    pub(crate) fn wait_for(
        &self,
        revision: FontRevision,
        wait_max: Duration,
    ) -> Option<PublishedFont> {
        let deadline = Instant::now() + wait_max;
        let mut published = self.lock();
        loop {
            if published.is_some_and(|font| font.revision >= revision) {
                return *published;
            }
            let now = Instant::now();
            if now >= deadline {
                return *published;
            }
            published = self
                .changed
                .wait_timeout(published, deadline - now)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
}

/// When the renderer started for a render thread's GL context, and how long that took.
#[derive(Clone, Copy, Debug)]
pub(crate) struct RendererStart {
    pub(crate) finished: Instant,
    /// Starting the renderer, the custom shaders' compilation included.
    pub(crate) setup: Duration,
    /// Compiling and linking the custom shaders' programs.
    pub(crate) shader_compile: Duration,
}

/// A cell of the grid, as the last drawn frame shows it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct DrawnCursor {
    pub(crate) column: u16,
    pub(crate) row: u16,
}

/// How the render thread's renderer stands.
#[derive(Clone, Debug, Default)]
pub(crate) struct RenderStatus {
    /// When the first renderer started.
    pub(crate) renderer_start: Option<RendererStart>,
    /// Why the renderer cannot draw, which the canvas draws in place of frames.
    pub(crate) failure: Option<String>,
    /// How frames reach GTK, once a render thread chose; it stays chosen for later ones.
    pub(crate) handoff: Option<FrameHandoff>,
    /// Whether the renderer runs custom shaders whose glass passes work; `None` before a renderer
    /// started.
    pub(crate) draws_glass: Option<bool>,
    pub(crate) shared_cell: Option<CellPixelSize>,
    /// The cursor's cell in the last drawn frame, where the input method places its popups.
    pub(crate) cursor: Option<DrawnCursor>,
}

#[cfg(test)]
mod tests {
    use super::*;

    const WAIT_MAX: Duration = Duration::from_secs(5);
    const BUDGET: Duration = Duration::from_millis(10);
    const LATE: Duration = Duration::from_millis(20);

    fn frame(generation: GeometryGeneration) -> DrawnFrame<()> {
        DrawnFrame {
            pixels: FramePixels::Memory {
                width: 1,
                height: 1,
                bytes: vec![0; 4],
            },
            generation,
            output_of: None,
            output_sequence: OutputSequence::default(),
            opacity: FrameOpacity::Opaque,
        }
    }

    fn output_frame(generation: GeometryGeneration) -> DrawnFrame<()> {
        DrawnFrame {
            output_of: Some(()),
            ..frame(generation)
        }
    }

    fn drawing_exchange() -> FrameExchange<()> {
        let exchange = FrameExchange::default();
        exchange.set_drawing(true);
        exchange
    }

    #[test]
    fn a_snapshot_asking_for_a_drawn_geometry_takes_its_frame_without_waiting() {
        let exchange = drawing_exchange();
        let drawn = GeometryGeneration::default().next();
        let _ = exchange.publish(frame(drawn), Some(Duration::ZERO));
        let taken = exchange.take(drawn, WAIT_MAX, BUDGET);
        assert_eq!(taken.wait, GeometryWaitOutcome::Unchanged);
        assert_eq!(taken.frame.map(|frame| frame.generation), Some(drawn));
    }

    #[test]
    fn a_snapshot_whose_geometry_never_comes_times_out_at_its_deadline() {
        let exchange = drawing_exchange();
        let wanted = GeometryGeneration::default().next();
        let taken = exchange.take(wanted, Duration::from_millis(1), BUDGET);
        let deadline = match taken.wait {
            GeometryWaitOutcome::TimedOut { deadline } => Some(deadline),
            _ => None,
        };
        assert!(
            deadline.is_some_and(|deadline| deadline <= Instant::now()),
            "the wait ended as {:?}",
            taken.wait
        );
        assert!(taken.frame.is_none());
    }

    #[test]
    fn three_late_frames_of_new_geometries_stop_the_wait_and_the_third_says_so() {
        let exchange = drawing_exchange();
        let _ = exchange.take(GeometryGeneration::default(), WAIT_MAX, BUDGET);
        let mut generation = GeometryGeneration::default();
        let arrivals: Vec<GeometryArrival> = (0..3)
            .filter_map(|_| {
                generation = generation.next();
                exchange.publish(frame(generation), Some(LATE)).arrival
            })
            .collect();
        assert_eq!(
            arrivals
                .iter()
                .map(|arrival| (arrival.budget, arrival.stopped_the_wait))
                .collect::<Vec<_>>(),
            [(BUDGET, false), (BUDGET, false), (BUDGET, true)]
        );
        let taken = exchange.take(generation.next(), WAIT_MAX, BUDGET);
        assert_eq!(taken.wait, GeometryWaitOutcome::Skipped);
        assert_eq!(taken.frame.map(|frame| frame.generation), Some(generation));
    }

    #[test]
    fn an_untaken_frame_without_output_yields_to_undrawn_output() {
        let exchange = drawing_exchange();
        let generation = GeometryGeneration::default();
        let _ = exchange.publish(frame(generation), None);
        assert!(!exchange.holds_back(generation, ShownOutput::Undrawn));
        assert!(exchange.holds_back(generation, ShownOutput::Drawn));
    }

    #[test]
    fn an_untaken_frame_with_output_holds_back_further_output_until_taken() {
        let exchange = drawing_exchange();
        let generation = GeometryGeneration::default();
        let _ = exchange.publish(output_frame(generation), None);
        assert!(exchange.holds_back(generation, ShownOutput::Undrawn));
        let _ = exchange.take(generation, WAIT_MAX, BUDGET);
        assert!(!exchange.holds_back(generation, ShownOutput::Undrawn));
    }

    #[test]
    fn a_render_thread_that_draws_nothing_keeps_snapshots_from_waiting() {
        let exchange = FrameExchange::<()>::default();
        let taken = exchange.take(GeometryGeneration::default().next(), WAIT_MAX, BUDGET);
        assert_eq!(taken.wait, GeometryWaitOutcome::NotDrawing);
    }
}
