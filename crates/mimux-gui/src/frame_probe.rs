//! Hooks that hear the stages of each terminal frame: the render thread drawing it, and the main
//! thread taking it in the [`TerminalCanvas`](crate::terminal_canvas::TerminalCanvas)'s snapshot,
//! and how the snapshot's wait for frames of new geometries goes. [The frame budget
//! scene](crate::dev_agents::run_frame_budget) installs one to see where each thread's time goes,
//! and the glass scenes' drag one to check what that wait promises. Without a probe each thread
//! only checks that it has none.

pub(crate) mod drm_clients;

use mimux_gui::tab_terminal::OutputSequence;
use mimux_terminal_renderer::opengl::{DrawProbe, DrawStage};

use crate::render_thread::{GeometryArrival, GeometryGeneration, GeometryWaitOutcome};

/// A stage of the render thread's draw of a frame, in the order the stages end.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) enum RenderStage {
    /// The render thread started drawing a frame.
    Started,
    /// A pooled texture is bound as the frame's target.
    TargetBound,
    /// Closed tabs' images were freed and the custom shaders linked since were taken.
    Prepared,
    /// The shown tab's damaged rows were rebuilt: shaped, with new glyphs rasterized into the
    /// atlases.
    CellsRebuilt,
    /// A stage of the renderer's draw ended.
    Drawn(DrawStage),
    /// The cursor's blink and the shader's next frame followed the draw.
    Rendered,
    /// The GPU finished the frame, which left as a DMABUF or a readback into memory.
    Finished,
    /// The frame is in the slot the main thread takes it from, and the main thread was woken.
    Published,
}

/// A stage of the main thread taking a frame in the canvas's snapshot, in the order the stages
/// end.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) enum SnapshotStage {
    /// The canvas's snapshot asked for the newest frame.
    Started,
    /// The newest frame was taken, after waiting for one of the `wanted` geometry, the one the
    /// window shows, as `wait` says; the frame the canvas shows trails that geometry by `trail`
    /// snapshots. A new frame shows the program's output up to `output_sequence`.
    Taken {
        trail: u32,
        wanted: GeometryGeneration,
        wait: GeometryWaitOutcome,
        output_sequence: Option<OutputSequence>,
    },
    /// GSK has the frame's texture.
    Built,
    /// No new frame came, so the canvas shows its last one again.
    Kept,
}

/// Hears each stage of the terminal's frames end: [`RenderStage`]s on the render thread, with its
/// context current, and [`SnapshotStage`]s on the main thread.
pub(crate) trait FrameProbe: Send + Sync {
    fn render_stage_ended(&self, gl: &glow::Context, stage: RenderStage);

    fn snapshot_stage_ended(&self, stage: SnapshotStage);

    /// Hears, on the render thread, the first frame of a new geometry arrive.
    fn geometry_frame_arrived(&self, _arrival: GeometryArrival) {}

    /// Hears, on the render thread before [`RenderStage::Published`], which of the program's
    /// output the published frame shows.
    fn output_drawn(&self, _output_sequence: OutputSequence) {}
}

/// Tells `probe`, when there is one, that the render thread's `stage` ended.
pub(crate) fn mark_render(probe: Option<&dyn FrameProbe>, gl: &glow::Context, stage: RenderStage) {
    if let Some(probe) = probe {
        probe.render_stage_ended(gl, stage);
    }
}

/// Tells `probe`, when there is one, that the main thread's `stage` ended.
pub(crate) fn mark_snapshot(probe: Option<&dyn FrameProbe>, stage: SnapshotStage) {
    if let Some(probe) = probe {
        probe.snapshot_stage_ended(stage);
    }
}

/// Tells `probe`, when there is one, which of the program's output the frame it publishes shows.
pub(crate) fn mark_output_drawn(probe: Option<&dyn FrameProbe>, output_sequence: OutputSequence) {
    if let Some(probe) = probe {
        probe.output_drawn(output_sequence);
    }
}

/// Tells `probe`, when there is one, that the first frame of a new geometry arrived.
pub(crate) fn mark_arrival(probe: Option<&dyn FrameProbe>, arrival: GeometryArrival) {
    if let Some(probe) = probe {
        probe.geometry_frame_arrived(arrival);
    }
}

/// Relays the renderer's stages to a frame probe.
pub(crate) struct DrawRelay<'a>(pub(crate) &'a dyn FrameProbe);

impl DrawProbe for DrawRelay<'_> {
    fn stage_ended(&mut self, gl: &glow::Context, stage: DrawStage) {
        self.0.render_stage_ended(gl, RenderStage::Drawn(stage));
    }
}
