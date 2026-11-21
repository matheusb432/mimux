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
    /// The custom shaders ran, when the frame has any.
    CustomShadersDrawn,
    /// The glass strip and panes were blurred, when the frame has any and runs custom shaders.
    GlassDrawn,
    /// The offscreen target was copied into the caller's framebuffer, when the frame drew into it.
    Copied,
    /// The caller's GL bindings were restored and the driver's errors read.
    Finished,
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
