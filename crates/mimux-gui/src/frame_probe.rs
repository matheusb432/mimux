//! Hooks that hear the stages of each frame a
//! [`TerminalCanvas`](crate::terminal_canvas::TerminalCanvas) renders, which [the frame budget
//! scene](crate::dev_agents::run_frame_budget) installs to see where a frame's main-thread time
//! goes. A canvas without a probe only checks that it has none.

use mimux_terminal_renderer::opengl::{DrawProbe, DrawStage};

/// A stage of a canvas's frame, in the order the stages end.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) enum FrameStage {
    /// The canvas started rendering within GTK's snapshot; its context may not be current yet.
    Started,
    /// Its context is current, with a pooled texture bound as the frame's target.
    TargetBound,
    /// The resize handlers ran, when the frame covers other pixels than the last.
    Resized,
    /// The terminal surface freed closed tabs' images and took the custom shaders linked since.
    Prepared,
    /// The shown tab's damaged rows were rebuilt: shaped, with new glyphs rasterized into the
    /// atlases.
    CellsRebuilt,
    /// A stage of the renderer's draw ended.
    Drawn(DrawStage),
    /// The render handlers returned.
    Rendered,
    /// The frame was fenced, flushed, and handed to GSK as a texture.
    Lent,
}

/// Hears each [`FrameStage`] of a canvas's frames end. From [`FrameStage::TargetBound`] on, the
/// canvas's context is current.
pub(crate) trait FrameProbe {
    fn stage_ended(&self, gl: &glow::Context, stage: FrameStage);
}

/// Tells `probe`, when there is one, that `stage` ended.
pub(crate) fn mark(probe: Option<&dyn FrameProbe>, gl: &glow::Context, stage: FrameStage) {
    if let Some(probe) = probe {
        probe.stage_ended(gl, stage);
    }
}

/// Relays the renderer's stages to a frame probe.
pub(crate) struct DrawRelay<'a>(pub(crate) &'a dyn FrameProbe);

impl DrawProbe for DrawRelay<'_> {
    fn stage_ended(&mut self, gl: &glow::Context, stage: DrawStage) {
        self.0.stage_ended(gl, FrameStage::Drawn(stage));
    }
}
