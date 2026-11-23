//! Hooks that hear each stage of a frame
//! [`CellRenderer::draw_probed`](super::CellRenderer::draw_probed) draws, so a development check
//! can time a frame's stages on the CPU, and on the GPU through timer queries. Frames drawn without
//! a probe run the same code with one that does nothing, which the compiler removes.

/// A stage of a frame's drawing, in the order the stages end.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum DrawStage {
    /// The glyphs the font grid rasterized since the atlases' last upload reached their textures.
    AtlasesSynced,
    /// The cells and their images reached their buffers, unless the renderer held them already.
    CellsUploaded,
    /// The surface color, images, cell backgrounds, and text were drawn, unless nothing they read
    /// changed.
    CellPassesDrawn,
    /// The custom shader at `pass` in the chain, counted from zero, ran.
    CustomShaderDrawn { pass: usize },
    /// The custom shaders' held output was copied into the frame's picture, after the shaders
    /// ran into it or in place of running them, while the frame's glass moves.
    ShaderOutputCopied,
    /// The custom shaders ran, when the frame has any.
    CustomShadersDrawn,
    /// One step of a glass strip's or pane's blur ended. A frame downscales and blurs each slot
    /// in turn, then draws each one back.
    GlassStepDrawn { slot: GlassSlot, step: GlassStep },
    /// The glass strip and panes were blurred, when the frame has any and runs custom shaders.
    GlassDrawn,
    /// The offscreen target was copied into the caller's framebuffer, when the frame drew into it.
    Copied,
    /// The caller's GL bindings were restored and the driver's errors read.
    Finished,
}

/// What a glass step blurred.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum GlassSlot {
    /// The strip along the surface's left edge.
    Strip,
    /// The pane at `index` in the frame's glass panes.
    Pane { index: usize },
}

/// A step of blurring one glass slot, in the order a slot's steps run.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum GlassStep {
    /// The slot's area was copied out of the picture at half and then quarter size.
    Downscaled,
    /// The blur passes ran over the quarter-size copy.
    Blurred,
    /// The blur was drawn back over the slot's area of the picture.
    DrawnBack,
}

/// Hears each [`DrawStage`] of a frame end, with the renderer's context current.
pub trait DrawProbe {
    /// Called as `stage` ends.
    fn stage_ended(&mut self, gl: &glow::Context, stage: DrawStage);
}

/// The probe of frames drawn without one.
pub(super) struct Unprobed;

impl DrawProbe for Unprobed {
    #[inline]
    fn stage_ended(&mut self, _gl: &glow::Context, _stage: DrawStage) {}
}
