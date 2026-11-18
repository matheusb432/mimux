//! A GPU context with no window, on the calling thread, for drawing off the thread that draws
//! the window and for tests.
//!
//! [`HeadlessGl`] is an OpenGL context on Mesa's surfaceless EGL platform, which needs no
//! display, and [`OffscreenTarget`] is a framebuffer standing in for a window's drawable.

use std::{ffi::c_void, mem::DropGuard};

use glow::HasContext as _;

/// `EGL_PLATFORM_SURFACELESS_MESA` from `EGL_MESA_platform_surfaceless`.
const PLATFORM_SURFACELESS_MESA: khronos_egl::Enum = 0x31DD;
const EGL_LIBRARY: &str = "libEGL.so.1";

#[derive(Debug, thiserror::Error)]
pub enum HeadlessGlError {
    /// No headless OpenGL 4.3 context: libEGL, Mesa's surfaceless platform, or a capable
    /// driver is missing.
    #[error("no headless OpenGL context: {0}")]
    ContextUnavailable(String),
    #[error("the offscreen framebuffer failed: {0}")]
    Framebuffer(String),
}

/// A frame read back from an [`OffscreenTarget`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OffscreenPixels {
    pub width: u32,
    pub height: u32,
    /// Premultiplied RGBA8, four bytes a pixel, with rows packed from top to bottom.
    pub bytes: Vec<u8>,
}

/// An OpenGL 4.3 core context with no window or surface, on Mesa's surfaceless EGL platform.
///
/// libEGL is loaded at run time, so a host without it reports
/// [`HeadlessGlError::ContextUnavailable`] instead of failing to start. The context is
/// current on the creating thread for the value's lifetime.
pub struct HeadlessGl {
    egl: khronos_egl::DynamicInstance<khronos_egl::EGL1_5>,
    display: khronos_egl::Display,
    context: khronos_egl::Context,
    gl: glow::Context,
}

impl HeadlessGl {
    /// Creates the context and makes it current on this thread.
    pub fn new() -> Result<Self, HeadlessGlError> {
        let unavailable = |what: &str, error: &dyn std::fmt::Display| {
            HeadlessGlError::ContextUnavailable(format!("{what}: {error}"))
        };
        // SAFETY: libEGL.so.1 is the system's EGL loader, whose entry points match the EGL
        // 1.5 API the instance declares.
        let egl = unsafe {
            khronos_egl::DynamicInstance::<khronos_egl::EGL1_5>::load_required_from_filename(
                EGL_LIBRARY,
            )
        }
        .map_err(|error| unavailable(&format!("loading {EGL_LIBRARY}"), &error))?;
        // SAFETY: the surfaceless platform takes no native display.
        let display = unsafe {
            egl.get_platform_display(
                PLATFORM_SURFACELESS_MESA,
                khronos_egl::DEFAULT_DISPLAY,
                &[khronos_egl::ATTRIB_NONE],
            )
        }
        .map_err(|error| unavailable("opening the surfaceless EGL display", &error))?;
        let terminating_display = DropGuard::new(display, |display| {
            let _ = egl.terminate(display);
        });
        let context = Self::create_context(&egl, display)?;
        // SAFETY: the context is current on this thread, and every pointer comes from
        // eglGetProcAddress for that name or is null.
        let gl = unsafe {
            glow::Context::from_loader_function(|name| {
                egl.get_proc_address(name)
                    .map_or(std::ptr::null(), |function| function as *const c_void)
            })
        };
        DropGuard::dismiss(terminating_display);
        Ok(Self {
            egl,
            display,
            context,
            gl,
        })
    }

    fn create_context(
        egl: &khronos_egl::DynamicInstance<khronos_egl::EGL1_5>,
        display: khronos_egl::Display,
    ) -> Result<khronos_egl::Context, HeadlessGlError> {
        let unavailable = |what: &str, error: khronos_egl::Error| {
            HeadlessGlError::ContextUnavailable(format!("{what}: {error}"))
        };
        egl.initialize(display)
            .map_err(|error| unavailable("initializing EGL", error))?;
        egl.bind_api(khronos_egl::OPENGL_API)
            .map_err(|error| unavailable("selecting desktop OpenGL", error))?;
        let config = egl
            .choose_first_config(
                display,
                &[
                    khronos_egl::RENDERABLE_TYPE,
                    khronos_egl::OPENGL_BIT,
                    khronos_egl::SURFACE_TYPE,
                    khronos_egl::PBUFFER_BIT,
                    khronos_egl::NONE,
                ],
            )
            .map_err(|error| unavailable("choosing an EGL configuration", error))?
            .ok_or_else(|| {
                HeadlessGlError::ContextUnavailable(
                    "no EGL configuration renders desktop OpenGL".to_owned(),
                )
            })?;
        let context = egl
            .create_context(
                display,
                config,
                None,
                &[
                    khronos_egl::CONTEXT_MAJOR_VERSION,
                    4,
                    khronos_egl::CONTEXT_MINOR_VERSION,
                    3,
                    khronos_egl::CONTEXT_OPENGL_PROFILE_MASK,
                    khronos_egl::CONTEXT_OPENGL_CORE_PROFILE_BIT,
                    khronos_egl::NONE,
                ],
            )
            .map_err(|error| unavailable("creating an OpenGL 4.3 core context", error))?;
        if let Err(error) = egl.make_current(display, None, None, Some(context)) {
            let _ = egl.destroy_context(display, context);
            return Err(unavailable("making the context current", error));
        }
        Ok(context)
    }

    #[must_use]
    pub fn gl(&self) -> &glow::Context {
        &self.gl
    }
}

impl Drop for HeadlessGl {
    fn drop(&mut self) {
        let _ = self.egl.make_current(self.display, None, None, None);
        let _ = self.egl.destroy_context(self.display, self.context);
        let _ = self.egl.terminate(self.display);
    }
}

/// An RGBA8 framebuffer standing in for a window's drawable.
pub struct OffscreenTarget {
    framebuffer: glow::Framebuffer,
    renderbuffer: glow::Renderbuffer,
    width: u32,
    height: u32,
}

impl OffscreenTarget {
    /// Creates the framebuffer in the current context.
    pub fn new(gl: &glow::Context, width: u32, height: u32) -> Result<Self, HeadlessGlError> {
        let length = |value: u32| i32::try_from(value).unwrap_or(i32::MAX);
        // SAFETY: a context is current; the objects are freed on failure or by `destroy`.
        unsafe {
            let renderbuffer = gl
                .create_renderbuffer()
                .map_err(HeadlessGlError::Framebuffer)?;
            gl.bind_renderbuffer(glow::RENDERBUFFER, Some(renderbuffer));
            gl.renderbuffer_storage(
                glow::RENDERBUFFER,
                glow::RGBA8,
                length(width),
                length(height),
            );
            gl.bind_renderbuffer(glow::RENDERBUFFER, None);
            let framebuffer = match gl.create_framebuffer() {
                Ok(framebuffer) => framebuffer,
                Err(error) => {
                    gl.delete_renderbuffer(renderbuffer);
                    return Err(HeadlessGlError::Framebuffer(error));
                }
            };
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
            gl.framebuffer_renderbuffer(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::RENDERBUFFER,
                Some(renderbuffer),
            );
            let status = gl.check_framebuffer_status(glow::FRAMEBUFFER);
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            let target = Self {
                framebuffer,
                renderbuffer,
                width,
                height,
            };
            if status != glow::FRAMEBUFFER_COMPLETE {
                target.destroy(gl);
                return Err(HeadlessGlError::Framebuffer(format!(
                    "it is incomplete (status {status:#x})"
                )));
            }
            Ok(target)
        }
    }

    /// Binds the framebuffer for drawing and reading, as a GL area binds its own.
    pub fn bind(&self, gl: &glow::Context) {
        let length = |value: u32| i32::try_from(value).unwrap_or(i32::MAX);
        // SAFETY: the framebuffer was created in the current context.
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.framebuffer));
            gl.viewport(0, 0, length(self.width), length(self.height));
        }
    }

    /// Reads the framebuffer's pixels with rows from top to bottom.
    ///
    /// The sRGB encoding of a premultiplied linear color can exceed its alpha, which
    /// premultiplied pixels cannot hold, so such channels are clamped to the alpha.
    pub fn read(&self, gl: &glow::Context) -> Result<OffscreenPixels, HeadlessGlError> {
        let too_large =
            |_| HeadlessGlError::Framebuffer("its size does not fit in memory".to_owned());
        let row_bytes = usize::try_from(self.width).map_err(too_large)? * 4;
        let mut pixels = vec![0; row_bytes * usize::try_from(self.height).map_err(too_large)?];
        let length = |value: u32| i32::try_from(value).unwrap_or(i32::MAX);
        // SAFETY: the framebuffer was created in the current context and the buffer holds
        // exactly `width × height` RGBA pixels with rows packed to four bytes.
        unsafe {
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(self.framebuffer));
            gl.pixel_store_i32(glow::PACK_ALIGNMENT, 4);
            gl.read_pixels(
                0,
                0,
                length(self.width),
                length(self.height),
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelPackData::Slice(Some(&mut pixels)),
            );
        }
        let mut flipped = Vec::with_capacity(pixels.len());
        for row in pixels.chunks_exact(row_bytes).rev() {
            flipped.extend_from_slice(row);
        }
        for pixel in flipped.as_chunks_mut::<4>().0 {
            let alpha = pixel[3];
            for channel in &mut pixel[..3] {
                *channel = (*channel).min(alpha);
            }
        }
        Ok(OffscreenPixels {
            width: self.width,
            height: self.height,
            bytes: flipped,
        })
    }

    /// Frees the framebuffer; the context must be current.
    pub fn destroy(self, gl: &glow::Context) {
        // SAFETY: the objects were created in the current context and are deleted once.
        unsafe {
            gl.delete_framebuffer(self.framebuffer);
            gl.delete_renderbuffer(self.renderbuffer);
        }
    }
}
