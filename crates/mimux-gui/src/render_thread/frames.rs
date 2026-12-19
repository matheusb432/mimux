//! What the render thread draws its frames into and how it hands them to the main thread: a
//! framebuffer object, a pool of RGBA8 textures, each drawn into through an sRGB view of itself
//! where the driver makes one, and either a DMABUF of each texture or a CPU readback.
//!
//! A texture lent as a DMABUF returns to the pool once its [lease](PoolLease) drops: when GTK
//! releases the texture it built from it, or when a newer frame replaced it before the main thread
//! took it. The pool draws into a released texture again at once, since GTK releases it only
//! after the GPU work that read it finished, until [the pool makes new ones](TextureRotation).

use std::{
    rc::Rc,
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant},
};

use glow::HasContext as _;
use mimux_gui::headless_gl::{self, Egl, TextureViewFunction};

use super::{
    context::CanvasContext,
    dmabuf::{DmabufExport, ExportedTexture},
    exchange::{FramePixels, PoolLease},
    gpu_wait::GpuWait,
};
use crate::surface_layout::SurfacePixels;

/// Free textures the pool keeps for the next frame, as `GtkGLArea` keeps one; GTK and the frame
/// slot hold the others until they release them.
const FREE_TEXTURES_MAX: usize = 1;
/// How long the pool draws into a texture before it makes a new one, and the pause between frames
/// after which it does so at once. On NVIDIA a texture exported as a DMABUF may come to draw into
/// other memory than GTK reads (flutter/flutter#195821 reports it), and GTK then shows an old
/// picture; a new texture exports new memory, so a stale one leaves the window in bounded time.
const TEXTURE_LIFE_MAX: Duration = Duration::from_secs(30);
const DRAWING_PAUSE_MIN: Duration = Duration::from_secs(5);
/// Bounds each wait for the GPU to finish a frame, before it leaves the thread or before the
/// next one draws.
const GPU_WAIT_MAX: Duration = Duration::from_secs(1);

/// How the canvas's frames reach GTK.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum FrameHandoff {
    /// Each frame's texture as a DMABUF, which GTK's renderer reads without a copy.
    Dmabuf,
    /// Each frame read back into memory, for drivers that cannot share their textures.
    Readback,
}

impl FrameHandoff {
    /// Names the handoff, `dmabuf` or `readback`, which checks set to force the readback.
    pub(crate) const VARIABLE: &str = "MIMUX_GUI_FRAME_HANDOFF";

    /// The handoff [`Self::VARIABLE`] names, or [`Self::Dmabuf`].
    pub(crate) fn from_environment() -> Self {
        let Some(value) = std::env::var_os(Self::VARIABLE) else {
            return Self::Dmabuf;
        };
        match value.to_str().and_then(Self::parse) {
            Some(Self::Readback) => {
                eprintln!(
                    "the terminal's frames reach GTK through a CPU readback, as {}=readback asks",
                    Self::VARIABLE
                );
                Self::Readback
            }
            Some(Self::Dmabuf) => Self::Dmabuf,
            None => {
                eprintln!(
                    "{} takes dmabuf or readback, not {}, so frames reach GTK as DMABUFs",
                    Self::VARIABLE,
                    value.display()
                );
                Self::Dmabuf
            }
        }
    }

    fn parse(value: &str) -> Option<Self> {
        match value {
            "dmabuf" => Some(Self::Dmabuf),
            "readback" => Some(Self::Readback),
            _ => None,
        }
    }
}

/// The render thread's context, its framebuffer object, the textures frames render into, and how
/// they leave the thread.
pub(super) struct FrameTarget {
    context: CanvasContext,
    gl: glow::Context,
    framebuffer: glow::Framebuffer,
    textures: TexturePool,
    /// The export functions while frames leave as DMABUFs; `None` once they are read back.
    export: Option<DmabufExport>,
    gpu_wait: GpuWait,
    /// Only the first failed frame is logged, since a broken driver fails every frame.
    frame_failed: bool,
}

impl FrameTarget {
    /// Draws in `context`, current on this thread for the target's life; the reason when it
    /// cannot.
    pub(super) fn new(context: CanvasContext, handoff: FrameHandoff) -> Result<Self, String> {
        // SAFETY: the context is current.
        let gl = unsafe { headless_gl::load_gl(context.egl()) };
        // SAFETY: the context is current.
        let framebuffer = match unsafe { gl.create_framebuffer() } {
            Ok(framebuffer) => framebuffer,
            Err(error) => {
                context.destroy();
                return Err(format!("creating the terminal's framebuffer: {error}"));
            }
        };
        let export = match handoff {
            FrameHandoff::Readback => None,
            FrameHandoff::Dmabuf => DmabufExport::new(&context)
                .inspect_err(|reason| {
                    eprintln!("the terminal's frames reach GTK through a CPU readback: {reason}");
                })
                .ok(),
        };
        let gpu_wait = GpuWait::new(&context);
        let textures = TexturePool {
            texture_views: TextureViewFunction::load(context.egl()),
            ..TexturePool::default()
        };
        Ok(Self {
            context,
            gl,
            framebuffer,
            textures,
            export,
            gpu_wait,
            frame_failed: false,
        })
    }

    pub(super) const fn gl(&self) -> &glow::Context {
        &self.gl
    }

    pub(super) const fn handoff(&self) -> FrameHandoff {
        if self.export.is_some() {
            FrameHandoff::Dmabuf
        } else {
            FrameHandoff::Readback
        }
    }

    pub(super) fn idle_deadline(&self) -> Option<Instant> {
        self.textures.rotation.idle_deadline()
    }

    /// After a pause the next draw needs fresh textures. GTK keeps its own references
    /// to exported frames, just as when the render thread shuts down.
    pub(super) fn release_if_idle(&mut self, now: Instant) -> bool {
        if !self.textures.rotation.take_pause(now) {
            return false;
        }
        // Late leases must not return a GL name reused by the next pool.
        self.textures.released = Arc::default();
        // SAFETY: the render context is current and no draw is in progress.
        unsafe {
            self.gl
                .bind_framebuffer(glow::FRAMEBUFFER, Some(self.framebuffer));
            self.gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                None,
                0,
            );
            self.gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            self.textures.destroy(&self.gl, &self.context);
        }
        true
    }

    /// Reads frames back from now on, as when GTK did not take a DMABUF.
    pub(super) fn read_back_from_now_on(&mut self) {
        if self.export.take().is_some() {
            eprintln!("the terminal's frames reach GTK through a CPU readback from now on");
        }
    }

    /// GL entry points loaded anew, with the library that keeps them valid.
    pub(super) fn load_gl(&self) -> (glow::Context, Rc<Egl>) {
        // SAFETY: the context is current on this thread for the target's life.
        let gl = unsafe { headless_gl::load_gl(self.context.egl()) };
        (gl, Rc::clone(self.context.egl()))
    }

    fn report_failed_frame(&mut self, failure: &str) {
        if !std::mem::replace(&mut self.frame_failed, true) {
            eprintln!("{failure}, and later failures go unreported");
        }
    }

    /// Binds a texture of `pixels` as the framebuffer's color, for drawing; `None` when the
    /// driver cannot draw into it.
    pub(super) fn bind(&mut self, pixels: SurfacePixels) -> Option<PooledTexture> {
        let size = TextureSize::from_pixels(pixels)?;
        // SAFETY: the context is current, and frames are handed off in it.
        if !unsafe { self.gpu_wait.finish_previous(&self.gl, GPU_WAIT_MAX) } {
            self.report_failed_frame(&format!(
                "the GPU did not finish the terminal's previous frame within {GPU_WAIT_MAX:?}"
            ));
        }
        // SAFETY: the context is current, and the pool's textures and the framebuffer belong to
        // it.
        unsafe {
            let texture = match self.textures.acquire(&self.gl, &self.context, size) {
                Ok(texture) => texture,
                Err(error) => {
                    self.report_failed_frame(&format!(
                        "the terminal's frame has no texture: {error}"
                    ));
                    return None;
                }
            };
            self.gl
                .bind_framebuffer(glow::FRAMEBUFFER, Some(self.framebuffer));
            self.gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(texture.srgb_view.unwrap_or(texture.texture)),
                0,
            );
            let status = self.gl.check_framebuffer_status(glow::FRAMEBUFFER);
            if status != glow::FRAMEBUFFER_COMPLETE {
                self.gl.bind_framebuffer(glow::FRAMEBUFFER, None);
                self.textures.give_back(&self.gl, &self.context, texture);
                self.report_failed_frame(&format!(
                    "the terminal's framebuffer is incomplete ({status:#x})"
                ));
                return None;
            }
            self.gl.viewport(0, 0, size.width, size.height);
            Some(texture)
        }
    }

    /// The frame drawn into `target` once GTK may read it, as a DMABUF lent from the pool or
    /// read back into memory; a DMABUF the driver cannot export turns this and later frames to the
    /// readback.
    pub(super) fn finish(&mut self, target: PooledTexture) -> Option<FramePixels> {
        match self.export {
            Some(export) => match self.lend_dmabuf(export, target) {
                Ok(pixels) => Some(pixels),
                Err((target, reason)) => {
                    eprintln!(
                        "the terminal's frames reach GTK through a CPU readback from now on: {reason}"
                    );
                    self.export = None;
                    self.read_back(target)
                }
            },
            None => self.read_back(target),
        }
    }

    /// Lends `target` as a DMABUF once GTK may read it, exporting it first if it has
    /// not been; hands the target back with the reason when that fails.
    fn lend_dmabuf(
        &mut self,
        export: DmabufExport,
        mut target: PooledTexture,
    ) -> Result<FramePixels, (PooledTexture, String)> {
        if target.export.is_none() {
            // SAFETY: the context is current, and the pool allocated the texture's storage.
            match unsafe { export.export(&self.context, target.texture) } {
                Ok(exported) => {
                    self.textures.note_format(&exported);
                    target.export = Some(exported);
                }
                Err(reason) => return Err((target, reason)),
            }
        }
        let Some(dmabuf) = target
            .export
            .as_ref()
            .map(|exported| Arc::clone(&exported.dmabuf))
        else {
            return Err((target, "the frame's texture has no DMABUF".to_owned()));
        };
        self.hand_off_gpu_work();
        let (width, height) = target.size.unsigned();
        let lease = PoolLease::new(target.texture, Arc::clone(&self.textures.released));
        self.textures.lent.push(target);
        Ok(FramePixels::Dmabuf {
            dmabuf,
            width,
            height,
            lease,
        })
    }

    /// Hands off what the context drew, waiting at most [`GPU_WAIT_MAX`] where the GPU has to
    /// finish it first.
    fn hand_off_gpu_work(&mut self) {
        // SAFETY: the context is current on this thread, and `gl` holds its entry points.
        let finished = unsafe {
            self.gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            self.gpu_wait.finish(&self.context, &self.gl, GPU_WAIT_MAX)
        };
        if !finished {
            self.report_failed_frame(&format!(
                "the GPU did not finish the terminal's frame within {GPU_WAIT_MAX:?}, so GTK may show it unfinished"
            ));
        }
    }

    /// Reads `target` back into memory, rows from the bottom up as GL keeps them, and returns it
    /// to the pool.
    fn read_back(&mut self, target: PooledTexture) -> Option<FramePixels> {
        let size = target.size;
        let (width, height) = size.unsigned();
        let row_bytes = usize::try_from(width).ok()?.checked_mul(4)?;
        let mut bytes = vec![0_u8; row_bytes.checked_mul(usize::try_from(height).ok()?)?];
        // SAFETY: the context is current, the framebuffer holds the target, and the buffer holds
        // exactly its pixels in RGBA8 rows packed to four bytes.
        unsafe {
            self.gl
                .bind_framebuffer(glow::READ_FRAMEBUFFER, Some(self.framebuffer));
            // The texture itself, rather than its sRGB view, reads its bytes as they are.
            self.gl.framebuffer_texture_2d(
                glow::READ_FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(target.texture),
                0,
            );
            self.gl.pixel_store_i32(glow::PACK_ALIGNMENT, 4);
            self.gl.read_pixels(
                0,
                0,
                size.width,
                size.height,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelPackData::Slice(Some(&mut bytes)),
            );
            self.gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            self.textures.give_back(&self.gl, &self.context, target);
        }
        Some(FramePixels::Memory {
            width,
            height,
            bytes,
        })
    }

    /// Frees the textures and the framebuffer and destroys the context. Frames GTK still holds
    /// keep their DMABUFs.
    pub(super) fn destroy(mut self) {
        // SAFETY: the context is current, and every object belongs to it.
        unsafe {
            self.gpu_wait.finish_previous(&self.gl, Duration::ZERO);
            self.textures.destroy(&self.gl, &self.context);
            self.gl.delete_framebuffer(self.framebuffer);
        }
        self.context.destroy();
    }
}

/// A frame's texture size, in the `i32` GL takes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct TextureSize {
    width: i32,
    height: i32,
}

impl TextureSize {
    fn from_pixels(pixels: SurfacePixels) -> Option<Self> {
        Some(Self {
            width: i32::try_from(pixels.width).ok()?,
            height: i32::try_from(pixels.height).ok()?,
        })
    }

    #[expect(clippy::cast_sign_loss, reason = "sizes come from unsigned pixels")]
    const fn unsigned(self) -> (u32, u32) {
        (self.width as u32, self.height as u32)
    }
}

/// A texture of the pool, with the DMABUF exported from it once a frame went out as one.
pub(super) struct PooledTexture {
    texture: glow::Texture,
    /// An sRGB view of the texture, which frames draw through, so the renderer's custom shaders
    /// encode their linear colors straight into the texture; `None` where the driver made none.
    srgb_view: Option<glow::Texture>,
    size: TextureSize,
    generation: TextureGeneration,
    export: Option<ExportedTexture>,
}

impl PooledTexture {
    /// # Safety
    ///
    /// The texture's context must be current.
    unsafe fn delete(self, gl: &glow::Context, context: &CanvasContext) {
        // SAFETY: guaranteed by the caller.
        unsafe {
            if let Some(view) = self.srgb_view {
                gl.delete_texture(view);
            }
            gl.delete_texture(self.texture);
        }
        if let Some(export) = self.export {
            export.destroy(context.egl(), context.display());
        }
    }
}

/// Textures made since the pool last drew into new ones.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct TextureGeneration(u64);

/// Moves the pool to a new [`TextureGeneration`] after a pause in drawing or once its textures
/// reach [their life](TEXTURE_LIFE_MAX).
#[derive(Debug, Default)]
struct TextureRotation {
    generation: TextureGeneration,
    started: Option<Instant>,
    last_frame: Option<Instant>,
}

impl TextureRotation {
    fn idle_deadline(&self) -> Option<Instant> {
        self.last_frame.map(|last| last + DRAWING_PAUSE_MIN)
    }

    fn take_pause(&mut self, now: Instant) -> bool {
        if self.idle_deadline().is_some_and(|deadline| now >= deadline) {
            self.last_frame = None;
            self.started = None;
            self.generation = TextureGeneration(self.generation.0.wrapping_add(1));
            return true;
        }
        false
    }

    /// The generation a frame drawn at `now` uses textures of.
    fn generation_at(&mut self, now: Instant) -> TextureGeneration {
        self.take_pause(now);
        let aged = self
            .started
            .is_some_and(|started| now.saturating_duration_since(started) >= TEXTURE_LIFE_MAX);
        if aged || self.started.is_none() {
            if self.started.is_some() {
                self.generation = TextureGeneration(self.generation.0.wrapping_add(1));
            }
            self.started = Some(now);
        }
        self.last_frame = Some(now);
        self.generation
    }
}

/// Textures the render thread draws frames into, reused once their leases drop.
#[derive(Default)]
struct TexturePool {
    rotation: TextureRotation,
    free: Vec<PooledTexture>,
    lent: Vec<PooledTexture>,
    /// Lent textures whose leases dropped, on any thread: GDK may release a texture on any.
    released: Arc<Mutex<Vec<glow::Texture>>>,
    /// The format of the first DMABUF exported, once one was.
    exported: Option<String>,
    /// Makes new textures' sRGB views, until the driver refuses one.
    texture_views: Option<TextureViewFunction>,
}

impl TexturePool {
    /// Logs the format of the first DMABUF the render thread exported.
    fn note_format(&mut self, exported: &ExportedTexture) {
        if self.exported.is_none() {
            let format = exported.dmabuf.describe();
            eprintln!("the terminal's frames reach GTK as DMABUFs in {format}");
            self.exported = Some(format);
        }
    }

    /// A texture of `size` to draw into: a released one, or a new one.
    ///
    /// # Safety
    ///
    /// The pool's context must be current.
    unsafe fn acquire(
        &mut self,
        gl: &glow::Context,
        context: &CanvasContext,
        size: TextureSize,
    ) -> Result<PooledTexture, String> {
        let generation = self.rotation.generation_at(Instant::now());
        // SAFETY: guaranteed by the caller.
        unsafe {
            self.reclaim(gl, context);
            let mut found = None;
            for texture in std::mem::take(&mut self.free) {
                if texture.generation != generation {
                    texture.delete(gl, context);
                } else if found.is_none() && texture.size == size {
                    found = Some(texture);
                } else if texture.size == size {
                    self.free.push(texture);
                } else {
                    texture.delete(gl, context);
                }
            }
            if let Some(texture) = found {
                return Ok(texture);
            }
            if let Some(views) = self.texture_views {
                match views.srgb_viewed_texture(gl, size.width, size.height) {
                    Ok(viewed) => {
                        return Ok(PooledTexture {
                            texture: viewed.texture,
                            srgb_view: Some(viewed.view),
                            size,
                            generation,
                            export: None,
                        });
                    }
                    Err(error) => {
                        eprintln!(
                            "the terminal's frames draw without sRGB views from now on, so custom \
                             shaders over linearly blended cells copy their picture: {error}"
                        );
                        self.texture_views = None;
                    }
                }
            }
            let texture = gl.create_texture()?;
            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            for (parameter, value) in [
                (glow::TEXTURE_MIN_FILTER, glow::NEAREST),
                (glow::TEXTURE_MAG_FILTER, glow::NEAREST),
                (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
                (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
            ] {
                #[expect(clippy::cast_possible_wrap, reason = "GL enums fit in i32")]
                gl.tex_parameter_i32(glow::TEXTURE_2D, parameter, value as i32);
            }
            #[expect(clippy::cast_possible_wrap, reason = "GL enums fit in i32")]
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGBA8 as i32,
                size.width,
                size.height,
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(None),
            );
            gl.bind_texture(glow::TEXTURE_2D, None);
            Ok(PooledTexture {
                texture,
                srgb_view: None,
                size,
                generation,
                export: None,
            })
        }
    }

    /// Returns the textures GTK released to the free list, freeing those beyond
    /// [`FREE_TEXTURES_MAX`].
    ///
    /// # Safety
    ///
    /// The pool's context must be current.
    unsafe fn reclaim(&mut self, gl: &glow::Context, context: &CanvasContext) {
        let released =
            std::mem::take(&mut *self.released.lock().unwrap_or_else(PoisonError::into_inner));
        for texture in released {
            let Some(index) = self.lent.iter().position(|lent| lent.texture == texture) else {
                continue;
            };
            // GTK 4.24.1's GL and Vulkan renderers release a texture only after the GPU finished
            // reading it: each frame's ops hold the texture's image until the frame's fence
            // signals (gsk/gpu/gskglframe.c:62, gsk/gpu/gskvulkanframe.c:139,
            // gsk/gpu/gskgpushaderop.c:27), and an image in use holds its texture
            // (gsk/gpu/gskgpuimage.c:97).
            let lent = self.lent.remove(index);
            // SAFETY: guaranteed by the caller.
            unsafe { self.give_back(gl, context, lent) };
        }
    }

    /// Keeps `texture` for a later frame, or frees it when the pool holds enough or has moved to
    /// a newer generation.
    ///
    /// # Safety
    ///
    /// The pool's context must be current.
    unsafe fn give_back(
        &mut self,
        gl: &glow::Context,
        context: &CanvasContext,
        texture: PooledTexture,
    ) {
        if texture.generation == self.rotation.generation && self.free.len() < FREE_TEXTURES_MAX {
            self.free.push(texture);
        } else {
            // SAFETY: guaranteed by the caller.
            unsafe { texture.delete(gl, context) };
        }
    }

    /// Frees every texture; DMABUFs GTK still holds stay valid until it releases them.
    ///
    /// # Safety
    ///
    /// The pool's context must be current.
    unsafe fn destroy(&mut self, gl: &glow::Context, context: &CanvasContext) {
        for texture in self.lent.drain(..).chain(self.free.drain(..)) {
            // SAFETY: guaranteed by the caller.
            unsafe { texture.delete(gl, context) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idle_cleanup_follows_the_latest_frame_and_disarms_after_release() {
        let mut rotation = TextureRotation::default();
        let start = Instant::now();
        assert_eq!(rotation.idle_deadline(), None);
        rotation.generation_at(start);
        let later = start + Duration::from_millis(16);
        rotation.generation_at(later);
        assert!(!rotation.take_pause(start + DRAWING_PAUSE_MIN));
        assert_eq!(rotation.idle_deadline(), Some(later + DRAWING_PAUSE_MIN));
        assert!(rotation.take_pause(later + DRAWING_PAUSE_MIN));
        assert_eq!(rotation.idle_deadline(), None);
        rotation.generation_at(later + DRAWING_PAUSE_MIN);
        assert_eq!(
            rotation.idle_deadline(),
            Some(later + DRAWING_PAUSE_MIN * 2)
        );
    }

    #[test]
    fn frames_in_quick_succession_share_textures() {
        let mut rotation = TextureRotation::default();
        let start = Instant::now();
        let first = rotation.generation_at(start);
        let later = rotation.generation_at(start + Duration::from_millis(16));
        assert_eq!(first, later);
    }

    #[test]
    fn a_pause_in_drawing_makes_the_next_frame_use_new_textures() {
        let mut rotation = TextureRotation::default();
        let start = Instant::now();
        let first = rotation.generation_at(start);
        let rested = rotation.generation_at(start + DRAWING_PAUSE_MIN);
        assert_ne!(first, rested);
        assert_eq!(
            rested,
            rotation.generation_at(start + DRAWING_PAUSE_MIN + Duration::from_millis(16))
        );
    }

    #[test]
    fn textures_drawn_into_without_pause_reach_their_life() {
        let mut rotation = TextureRotation::default();
        let start = Instant::now();
        let first = rotation.generation_at(start);
        let mut now = start;
        let step = Duration::from_secs(1);
        while now + step < start + TEXTURE_LIFE_MAX {
            now += step;
            assert_eq!(first, rotation.generation_at(now));
        }
        now += step;
        assert_ne!(first, rotation.generation_at(now));
    }

    #[test]
    fn the_handoff_variable_names_dmabuf_or_readback() {
        assert_eq!(FrameHandoff::parse("dmabuf"), Some(FrameHandoff::Dmabuf));
        assert_eq!(
            FrameHandoff::parse("readback"),
            Some(FrameHandoff::Readback)
        );
        assert_eq!(FrameHandoff::parse("Readback"), None);
        assert_eq!(FrameHandoff::parse(""), None);
    }
}
