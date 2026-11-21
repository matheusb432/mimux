//! The widget the terminal draws into. `GtkGLArea` sizes its framebuffer at the widget's whole
//! scale factor, which under fractional scaling, such as 150%, rounds up to 2, so GTK scales its
//! picture down to the surface and softens text. The canvas draws at the scale GDK draws its
//! surface at instead: each frame it finds the device pixels the widget covers, both edges
//! rounded to whole pixels, renders a texture of exactly that size, and draws it over exactly
//! those pixels, so GTK maps each texel to one pixel at whole and fractional scales alike.
//!
//! It renders through a framebuffer object of its own desktop OpenGL context into a texture from
//! a small pool, fences the drawing, and hands GSK the texture through `GdkGLTextureBuilder`.
//! GSK's OpenGL renderer waits on the fence and samples the texture directly; a Vulkan
//! renderer, which `GSK_RENDERER` can choose, exports it as a dmabuf. The texture returns to the
//! pool once GSK releases it. Without a context the canvas draws the error that kept it from
//! rendering, as `GtkGLArea` does.
//!
//! A canvas renders in each snapshot GTK takes of it, so `queue_draw` asks for a frame. Its render
//! and resize handlers run within the snapshot with its context current and its framebuffer
//! bound: resize handlers first, when the canvas covers other pixels than in its last frame. A
//! [frame probe](crate::frame_probe) set on the canvas hears each stage of its frames end.

use std::{
    cell::RefCell,
    ffi::c_void,
    rc::Rc,
    sync::{Arc, Mutex, PoisonError},
};

use glow::HasContext as _;
use gtk4::{gdk, glib, graphene, pango, prelude::*, subclass::prelude::*};
use libloading::os::unix::Library;

use crate::{
    frame_probe::FrameProbe,
    surface_layout::{FramebufferScale, SurfacePixels},
};

/// The renderer's shaders need OpenGL 4.3, as Ghostty 1.4.0's do.
const GL_VERSION_REQUIRED: (i32, i32) = (4, 3);
/// libepoxy is GTK's own GL dispatcher, so its entry points follow whichever context GDK made
/// current: EGL or GLX, desktop GL or GLES.
const EPOXY_LIBRARY: &str = "libepoxy.so.0";
const EPOXY_SYMBOL_PREFIX: &str = "epoxy_";
/// Free textures the pool keeps for the next frame, as `GtkGLArea` keeps one; GSK holds the
/// others until it drew them.
const FREE_TEXTURES_MAX: usize = 1;

type CanvasHandler = Rc<dyn Fn(&TerminalCanvas, SurfacePixels)>;

glib::wrapper! {
    pub(crate) struct TerminalCanvas(ObjectSubclass<imp::TerminalCanvas>)
        @extends gtk4::Widget,
        @implements gtk4::Accessible, gtk4::Buildable, gtk4::ConstraintTarget;
}

impl TerminalCanvas {
    /// An expanding canvas that takes the keyboard when clicked.
    pub(crate) fn new() -> Self {
        glib::Object::builder()
            .property("hexpand", true)
            .property("vexpand", true)
            .property("focusable", true)
            .property("focus-on-click", true)
            .build()
    }

    /// Runs `render` in each frame, with the canvas's context current and a framebuffer of the
    /// given pixels bound for drawing.
    pub(crate) fn connect_render(&self, render: impl Fn(&Self, SurfacePixels) + 'static) {
        self.imp()
            .render_handlers
            .borrow_mut()
            .push(Rc::new(render));
    }

    /// Runs `resize` before a frame that covers other pixels than the last, or the first frame
    /// after the canvas realized, with that frame's pixels.
    pub(crate) fn connect_resize(&self, resize: impl Fn(&Self, SurfacePixels) + 'static) {
        self.imp()
            .resize_handlers
            .borrow_mut()
            .push(Rc::new(resize));
    }

    /// Has `probe` hear the stages of each frame from the next one on, or no probe.
    pub(crate) fn set_frame_probe(&self, probe: Option<Rc<dyn FrameProbe>>) {
        self.imp().frame_probe.replace(probe);
    }

    /// The probe hearing the stages of each frame, when one does.
    pub(crate) fn frame_probe(&self) -> Option<Rc<dyn FrameProbe>> {
        self.imp().frame_probe.borrow().clone()
    }

    /// Makes the canvas's context current; false without one.
    pub(crate) fn make_current(&self) -> bool {
        let gl = self.imp().gl.borrow();
        gl.as_ref()
            .inspect(|gl| gl.context.make_current())
            .is_some()
    }

    /// The error that keeps the canvas from rendering, which it draws in place of frames.
    pub(crate) fn error(&self) -> Option<glib::Error> {
        self.imp().error.borrow().clone()
    }

    /// Draws `error` in place of frames from now on, or frames again without one.
    pub(crate) fn set_error(&self, error: Option<&glib::Error>) {
        self.imp().error.replace(error.cloned());
        self.queue_draw();
    }

    /// The pixels the canvas covers on its surface; `None` before it lies on one, or while it is
    /// empty.
    pub(crate) fn pixels(&self) -> Option<SurfacePixels> {
        placement(self).map(|placement| placement.pixels)
    }

    /// Where the canvas's frames lie on its surface's device pixels; `None` before it lies on a
    /// surface, or while it is empty.
    pub(crate) fn surface_frame(&self) -> Option<SurfaceFrame> {
        placement(self).map(|placement| SurfaceFrame {
            x: placement.device_x,
            y: placement.device_y,
            pixels: placement.pixels,
        })
    }

    /// The texture of the last frame, while GTK still holds it to show. Its rows run from the
    /// bottom up, as GL draws them.
    pub(crate) fn shown_texture(&self) -> Option<gdk::Texture> {
        let gl = self.imp().gl.borrow();
        gl.as_ref()?.textures.newest_lent().map(Cast::upcast)
    }
}

/// Where a canvas's frames lie on its surface: the device pixel their first pixel covers, and
/// their pixels.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SurfaceFrame {
    pub(crate) x: i64,
    pub(crate) y: i64,
    pub(crate) pixels: SurfacePixels,
}

impl Default for TerminalCanvas {
    fn default() -> Self {
        Self::new()
    }
}

mod imp {
    use std::{
        cell::{Cell, RefCell},
        rc::Rc,
    };

    use gtk4::{gdk, glib, graphene, prelude::*, subclass::prelude::*};

    use super::{CanvasGl, CanvasHandler, draw_error, placement, run_handlers, watch_scale};
    use crate::{
        frame_probe::{FrameProbe, FrameStage},
        surface_layout::SurfacePixels,
    };

    #[derive(Default)]
    pub(crate) struct TerminalCanvas {
        pub(super) gl: RefCell<Option<CanvasGl>>,
        pub(super) error: RefCell<Option<glib::Error>>,
        pub(super) render_handlers: RefCell<Vec<CanvasHandler>>,
        pub(super) resize_handlers: RefCell<Vec<CanvasHandler>>,
        /// The pixels the last frame covered, which resize handlers last heard.
        pub(super) drawn_pixels: Cell<Option<SurfacePixels>>,
        /// The surface whose scale changes [`watch_scale`] follows.
        pub(super) scale_watch: RefCell<Option<(gdk::Surface, glib::SignalHandlerId)>>,
        pub(super) frame_probe: RefCell<Option<Rc<dyn FrameProbe>>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for TerminalCanvas {
        const NAME: &'static str = "MimuxTerminalCanvas";
        type Type = super::TerminalCanvas;
        type ParentType = gtk4::Widget;
    }

    impl ObjectImpl for TerminalCanvas {}

    impl WidgetImpl for TerminalCanvas {
        fn realize(&self) {
            self.parent_realize();
            let canvas = self.obj();
            self.drawn_pixels.set(None);
            match CanvasGl::new(&canvas) {
                Ok(gl) => {
                    self.error.replace(None);
                    self.gl.replace(Some(gl));
                }
                Err(error) => {
                    self.error.replace(Some(error));
                }
            }
            self.scale_watch.replace(watch_scale(&canvas));
        }

        /// Runs after the handlers connected to `unrealize`, which free their GPU objects first.
        fn unrealize(&self) {
            if let Some((surface, handler)) = self.scale_watch.take() {
                surface.disconnect(handler);
            }
            if let Some(gl) = self.gl.take() {
                gl.destroy();
            }
            self.error.replace(None);
            self.drawn_pixels.set(None);
            self.parent_unrealize();
        }

        fn snapshot(&self, snapshot: &gtk4::Snapshot) {
            let canvas = self.obj();
            let Some(placement) = placement(&canvas) else {
                return;
            };
            let error = self.error.borrow().clone();
            if let Some(error) = error {
                draw_error(&canvas, snapshot, &error);
                return;
            }
            let Some(texture) = self.render_frame(&canvas, placement.pixels) else {
                return;
            };
            let bounds = placement.bounds;
            // GL draws its rows from the bottom up and GSK reads a texture's from the top down,
            // so the texture draws flipped.
            snapshot.save();
            snapshot.translate(&graphene::Point::new(
                bounds.x(),
                bounds.y() + bounds.height(),
            ));
            snapshot.scale(1.0, -1.0);
            snapshot.append_texture(
                &texture,
                &graphene::Rect::new(0.0, 0.0, bounds.width(), bounds.height()),
            );
            snapshot.restore();
        }
    }

    impl TerminalCanvas {
        /// Renders a frame of `pixels` through the handlers and hands its texture to GSK.
        fn render_frame(
            &self,
            canvas: &super::TerminalCanvas,
            pixels: SurfacePixels,
        ) -> Option<gdk::Texture> {
            let probe = self.frame_probe.borrow().clone();
            let probe = probe.as_deref();
            self.mark(probe, FrameStage::Started);
            let target = self.gl.borrow_mut().as_mut()?.bind_target(pixels)?;
            self.mark(probe, FrameStage::TargetBound);
            if self.drawn_pixels.replace(Some(pixels)) != Some(pixels) {
                run_handlers(&self.resize_handlers, canvas, pixels);
            }
            self.mark(probe, FrameStage::Resized);
            run_handlers(&self.render_handlers, canvas, pixels);
            self.mark(probe, FrameStage::Rendered);
            let texture = self.gl.borrow_mut().as_mut()?.lend(target);
            self.mark(probe, FrameStage::Lent);
            texture
        }

        fn mark(&self, probe: Option<&dyn FrameProbe>, stage: FrameStage) {
            if let Some(probe) = probe
                && let Some(gl) = self.gl.borrow().as_ref()
            {
                probe.stage_ended(&gl.gl, stage);
            }
        }
    }
}

/// Runs each of `handlers` with the frame's `pixels`; the list is copied first, so a handler may
/// connect another.
fn run_handlers(
    handlers: &RefCell<Vec<CanvasHandler>>,
    canvas: &TerminalCanvas,
    pixels: SurfacePixels,
) {
    let handlers = handlers.borrow().clone();
    for handler in handlers {
        handler(canvas, pixels);
    }
}

/// Draws `canvas` again whenever its surface's scale changes, which GTK redraws its widgets for
/// only when the whole scale factor changes; `None` before the canvas lies on a surface.
fn watch_scale(canvas: &TerminalCanvas) -> Option<(gdk::Surface, glib::SignalHandlerId)> {
    let surface = canvas.native()?.surface()?;
    let weak = canvas.downgrade();
    let handler = surface.connect_scale_notify(move |_| {
        if let Some(canvas) = weak.upgrade() {
            canvas.queue_draw();
        }
    });
    Some((surface, handler))
}

/// Where a canvas lies on its surface's device pixels.
#[derive(Clone, Copy, Debug)]
struct Placement {
    pixels: SurfacePixels,
    /// The device pixel the framebuffer's first pixel covers.
    device_x: i64,
    device_y: i64,
    /// The pixels the framebuffer covers, in the canvas's logical coordinates.
    bounds: graphene::Rect,
}

/// The device pixels `canvas` covers on its surface, both edges rounded to whole pixels; `None`
/// before it lies on a surface, or while it is empty.
fn placement(canvas: &TerminalCanvas) -> Option<Placement> {
    let native = canvas.native()?;
    let scale = FramebufferScale::from_surface_scale(native.surface()?.scale())?;
    let origin = canvas.compute_point(&native, &graphene::Point::zero())?;
    let (surface_x, surface_y) = native.surface_transform();
    let (start_x, start_y) = (
        f64::from(origin.x()) + surface_x,
        f64::from(origin.y()) + surface_y,
    );
    let x = scale.device_span(start_x, f64::from(canvas.width()));
    let y = scale.device_span(start_y, f64::from(canvas.height()));
    let pixels = SurfacePixels::from_device_spans(x, y, scale)?;
    #[expect(
        clippy::cast_possible_truncation,
        reason = "widget coordinates fit in f32"
    )]
    let logical = |pixels: f64| scale.logical_f64(pixels) as f32;
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_precision_loss,
        reason = "widget coordinates fit in f32"
    )]
    let bounds = graphene::Rect::new(
        (scale.logical_f64(x.start as f64) - start_x) as f32,
        (scale.logical_f64(y.start as f64) - start_y) as f32,
        logical(f64::from(pixels.width)),
        logical(f64::from(pixels.height)),
    );
    Some(Placement {
        pixels,
        device_x: x.start,
        device_y: y.start,
        bounds,
    })
}

/// Draws `error`'s message centered across the canvas, in its text color.
fn draw_error(canvas: &TerminalCanvas, snapshot: &gtk4::Snapshot, error: &glib::Error) {
    let layout = canvas.create_pango_layout(Some(error.message()));
    layout.set_width(canvas.width().saturating_mul(pango::SCALE));
    layout.set_alignment(pango::Alignment::Center);
    let (_, height) = layout.pixel_size();
    snapshot.save();
    #[expect(clippy::cast_precision_loss, reason = "widget coordinates fit in f32")]
    snapshot.translate(&graphene::Point::new(
        0.0,
        (canvas.height() - height) as f32 / 2.0,
    ));
    snapshot.append_layout(&layout, &canvas.color());
    snapshot.restore();
}

/// Loads GL entry points through libepoxy; the returned library keeps them valid.
///
/// Requires a GL context to be current.
pub(crate) fn load_epoxy_gl() -> Result<(glow::Context, Library), libloading::Error> {
    // SAFETY: GTK already links libepoxy, so opening it runs no new initializers.
    let epoxy = unsafe { Library::new(EPOXY_LIBRARY) }?;
    // SAFETY: the caller made a GL context current, and every pointer comes from libepoxy's
    // dispatch table for that name or is null.
    let gl = unsafe { glow::Context::from_loader_function(|name| entry_point(&epoxy, name)) };
    Ok((gl, epoxy))
}

/// libepoxy exports each GL function as a function-pointer variable named `epoxy_<name>`.
fn entry_point(epoxy: &Library, name: &str) -> *const c_void {
    let symbol = format!("{EPOXY_SYMBOL_PREFIX}{name}");
    // SAFETY: the symbol, when present, is a data symbol holding a function pointer.
    match unsafe { epoxy.get::<*const *const c_void>(symbol.as_bytes()) } {
        // SAFETY: the variable lives in the loaded library and holds a valid dispatch pointer.
        Ok(variable) => unsafe { **variable },
        Err(_) => std::ptr::null(),
    }
}

/// The canvas's context, its framebuffer object, and the textures frames render into.
struct CanvasGl {
    context: gdk::GLContext,
    gl: glow::Context,
    framebuffer: glow::Framebuffer,
    textures: TexturePool,
    /// Only the first failed frame is logged, since a broken driver fails every frame.
    frame_failed: bool,
    /// Keeps the resolved function pointers valid for the context's lifetime.
    _epoxy: Library,
}

impl CanvasGl {
    fn new(canvas: &TerminalCanvas) -> Result<Self, glib::Error> {
        let not_available = |message: &str| glib::Error::new(gdk::GLError::NotAvailable, message);
        let surface = canvas
            .native()
            .and_then(|native| native.surface())
            .ok_or_else(|| not_available("the terminal lies on no surface"))?;
        let context = surface.create_gl_context()?;
        context.set_allowed_apis(gdk::GLAPI::GL);
        context.set_required_version(GL_VERSION_REQUIRED.0, GL_VERSION_REQUIRED.1);
        context.realize()?;
        context.make_current();
        let (gl, epoxy) = load_epoxy_gl()
            .map_err(|error| not_available(&format!("loading {EPOXY_LIBRARY}: {error}")))?;
        // SAFETY: the context is current.
        let framebuffer = unsafe { gl.create_framebuffer() }.map_err(|error| {
            not_available(&format!("creating the terminal's framebuffer: {error}"))
        })?;
        Ok(Self {
            context,
            gl,
            framebuffer,
            textures: TexturePool::default(),
            frame_failed: false,
            _epoxy: epoxy,
        })
    }

    fn report_failed_frame(&mut self, failure: &str) {
        if !std::mem::replace(&mut self.frame_failed, true) {
            eprintln!("{failure}, and later failures go unreported");
        }
    }

    /// Makes the context current and binds a texture of `pixels` as the framebuffer's color, for
    /// drawing; `None` when the driver cannot draw into it.
    fn bind_target(&mut self, pixels: SurfacePixels) -> Option<PooledTexture> {
        self.context.make_current();
        let size = TextureSize::of(pixels)?;
        // SAFETY: the context is current, and the pool's textures and the framebuffer belong to
        // it.
        unsafe {
            let texture = match self.textures.acquire(&self.gl, size) {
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
                Some(texture.texture),
                0,
            );
            let status = self.gl.check_framebuffer_status(glow::FRAMEBUFFER);
            if status != glow::FRAMEBUFFER_COMPLETE {
                self.gl.bind_framebuffer(glow::FRAMEBUFFER, None);
                self.textures.give_back(&self.gl, texture);
                self.report_failed_frame(&format!(
                    "the terminal's framebuffer is incomplete ({status:#x})"
                ));
                return None;
            }
            self.gl.viewport(0, 0, size.width, size.height);
            Some(texture)
        }
    }

    /// Fences what the handlers drew into `target` and hands it to GSK as a texture, which
    /// returns to the pool once GSK releases it.
    fn lend(&mut self, target: PooledTexture) -> Option<gdk::Texture> {
        self.context.make_current();
        // SAFETY: the context is current, and the framebuffer belongs to it.
        let fence = unsafe {
            self.gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            let fence = self.gl.fence_sync(glow::SYNC_GPU_COMMANDS_COMPLETE, 0);
            // GSK waits on the fence in its own context, which sees it only once flushed.
            self.gl.flush();
            fence
        };
        let fence = match fence {
            Ok(fence) => fence,
            Err(error) => {
                // SAFETY: the context is current and the texture belongs to it.
                unsafe { self.textures.give_back(&self.gl, target) };
                self.report_failed_frame(&format!(
                    "the terminal's frame could not be fenced: {error}"
                ));
                return None;
            }
        };
        let builder = gdk::GLTextureBuilder::new()
            .set_context(Some(&self.context))
            .set_id(target.texture.0.get())
            .set_width(target.size.width)
            .set_height(target.size.height)
            .set_format(gdk::MemoryFormat::B8g8r8a8Premultiplied)
            .set_sync(Some(fence.0.cast::<c_void>().cast_const()));
        let released = Arc::clone(&self.textures.released);
        let id = target.texture;
        // SAFETY: the builder names a live texture of the context, of its size and format, and
        // a fence of that context; neither is freed before the release function runs.
        let texture = unsafe {
            builder.build_with_release_func(move || {
                released
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(id);
            })
        };
        self.textures.lent.push(LentTexture {
            pooled: target,
            fence,
            shown: texture
                .downcast_ref::<gdk::GLTexture>()
                .map(ObjectExt::downgrade),
        });
        Some(texture)
    }

    /// Frees the textures and the framebuffer and lets the context go. Textures GSK still holds
    /// keep their pictures in memory.
    fn destroy(mut self) {
        self.context.make_current();
        for lent in &self.textures.lent {
            if let Some(texture) = lent.shown.as_ref().and_then(glib::WeakRef::upgrade) {
                texture.release();
            }
        }
        self.context.make_current();
        // SAFETY: the context is current, and every object belongs to it.
        unsafe {
            self.textures.destroy(&self.gl);
            self.gl.delete_framebuffer(self.framebuffer);
        }
        if gdk::GLContext::current().as_ref() == Some(&self.context) {
            gdk::GLContext::clear_current();
        }
    }
}

/// A frame's texture size, in the `i32` GL takes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct TextureSize {
    width: i32,
    height: i32,
}

impl TextureSize {
    fn of(pixels: SurfacePixels) -> Option<Self> {
        Some(Self {
            width: i32::try_from(pixels.width).ok()?,
            height: i32::try_from(pixels.height).ok()?,
        })
    }
}

#[derive(Clone, Copy, Debug)]
struct PooledTexture {
    texture: glow::Texture,
    size: TextureSize,
}

/// A texture GSK holds, the fence its frame was drawn behind, and the texture GSK was given.
struct LentTexture {
    pooled: PooledTexture,
    fence: glow::Fence,
    shown: Option<glib::WeakRef<gdk::GLTexture>>,
}

/// Textures the canvas renders frames into, reused once GSK releases them.
#[derive(Default)]
struct TexturePool {
    free: Vec<PooledTexture>,
    lent: Vec<LentTexture>,
    /// Lent textures GSK released. GDK may release a texture on any thread.
    released: Arc<Mutex<Vec<glow::Texture>>>,
}

impl TexturePool {
    /// The newest texture GSK still holds.
    fn newest_lent(&self) -> Option<gdk::GLTexture> {
        self.lent.last()?.shown.as_ref()?.upgrade()
    }

    /// A texture of `size` to draw into: a released one, or a new one.
    ///
    /// # Safety
    ///
    /// The pool's context must be current.
    unsafe fn acquire(
        &mut self,
        gl: &glow::Context,
        size: TextureSize,
    ) -> Result<PooledTexture, String> {
        // SAFETY: guaranteed by the caller.
        unsafe {
            self.reclaim(gl);
            let mut found = None;
            for texture in std::mem::take(&mut self.free) {
                if found.is_none() && texture.size == size {
                    found = Some(texture);
                } else if texture.size == size {
                    self.free.push(texture);
                } else {
                    gl.delete_texture(texture.texture);
                }
            }
            if let Some(texture) = found {
                return Ok(texture);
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
                glow::BGRA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(None),
            );
            gl.bind_texture(glow::TEXTURE_2D, None);
            Ok(PooledTexture { texture, size })
        }
    }

    /// Returns the textures GSK released to the free list, freeing their fences and the
    /// textures beyond [`FREE_TEXTURES_MAX`].
    ///
    /// # Safety
    ///
    /// The pool's context must be current.
    unsafe fn reclaim(&mut self, gl: &glow::Context) {
        let released =
            std::mem::take(&mut *self.released.lock().unwrap_or_else(PoisonError::into_inner));
        for texture in released {
            let Some(index) = self
                .lent
                .iter()
                .position(|lent| lent.pooled.texture == texture)
            else {
                continue;
            };
            let lent = self.lent.remove(index);
            // SAFETY: guaranteed by the caller.
            unsafe {
                gl.delete_sync(lent.fence);
                self.give_back(gl, lent.pooled);
            }
        }
    }

    /// Keeps `texture` for a later frame, or frees it when the pool holds enough.
    ///
    /// # Safety
    ///
    /// The pool's context must be current.
    unsafe fn give_back(&mut self, gl: &glow::Context, texture: PooledTexture) {
        if self.free.len() < FREE_TEXTURES_MAX {
            self.free.push(texture);
        } else {
            // SAFETY: guaranteed by the caller.
            unsafe { gl.delete_texture(texture.texture) };
        }
    }

    /// Frees every texture and fence.
    ///
    /// # Safety
    ///
    /// The pool's context must be current.
    unsafe fn destroy(&mut self, gl: &glow::Context) {
        // SAFETY: guaranteed by the caller.
        unsafe {
            for lent in self.lent.drain(..) {
                gl.delete_sync(lent.fence);
                gl.delete_texture(lent.pooled.texture);
            }
            for free in self.free.drain(..) {
                gl.delete_texture(free.texture);
            }
        }
    }
}
