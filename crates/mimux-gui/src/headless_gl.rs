//! GPU contexts with no window: OpenGL 4.3 core contexts made current without a surface.
//!
//! [`HeadlessGl`] is one on Mesa's surfaceless EGL platform, which needs no display, or on the
//! EGL device behind a [`DrmNode`], for drawing off the process that draws the window and for
//! tests. [`SurfacelessContext`] is one on an EGL display another owner set up, such as GDK's,
//! which the native terminal's render thread draws in. [`OffscreenTarget`] is a framebuffer
//! standing in for a window's drawable.

use std::{
    ffi::{CStr, c_char, c_void},
    mem::DropGuard,
    path::{Path, PathBuf},
};

use glow::HasContext as _;

/// `EGL_PLATFORM_SURFACELESS_MESA` from `EGL_MESA_platform_surfaceless`.
const PLATFORM_SURFACELESS_MESA: khronos_egl::Enum = 0x31DD;
/// `EGL_PLATFORM_DEVICE_EXT` from `EGL_EXT_platform_device`.
const PLATFORM_DEVICE_EXT: khronos_egl::Enum = 0x313F;
/// `EGL_DEVICE_EXT` from `EGL_EXT_device_query`.
const DEVICE_EXT: khronos_egl::Int = 0x322C;
/// `EGL_DRM_DEVICE_FILE_EXT` from `EGL_EXT_device_drm`.
const DRM_DEVICE_FILE_EXT: khronos_egl::Int = 0x3233;
/// `EGL_DRM_RENDER_NODE_FILE_EXT` from `EGL_EXT_device_drm_render_node`.
const DRM_RENDER_NODE_FILE_EXT: khronos_egl::Int = 0x3377;
/// EGL devices a lookup lists at most.
const DEVICES_MAX: usize = 16;
const SURFACELESS_CONTEXT_EXTENSION: &str = "EGL_KHR_surfaceless_context";
const EGL_LIBRARY: &str = "libEGL.so.1";

/// libEGL's entry points, loaded at run time.
pub type Egl = khronos_egl::DynamicInstance<khronos_egl::EGL1_5>;

type QueryDisplayAttrib = unsafe extern "system" fn(
    khronos_egl::EGLDisplay,
    khronos_egl::Int,
    *mut khronos_egl::Attrib,
) -> khronos_egl::Boolean;
type QueryDeviceString = unsafe extern "system" fn(*mut c_void, khronos_egl::Int) -> *const c_char;
type QueryDevices = unsafe extern "system" fn(
    khronos_egl::Int,
    *mut *mut c_void,
    *mut khronos_egl::Int,
) -> khronos_egl::Boolean;

#[derive(Debug, thiserror::Error)]
pub enum HeadlessGlError {
    /// No OpenGL 4.3 context: libEGL, the EGL platform or device, or a capable driver is
    /// missing.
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

/// A DRM device file that names a GPU, such as `/dev/dri/renderD128`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DrmNode(PathBuf);

impl DrmNode {
    #[must_use]
    pub const fn from_path(path: PathBuf) -> Self {
        Self(path)
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.0
    }
}

/// Loads libEGL, so a host without it reports [`HeadlessGlError::ContextUnavailable`] instead
/// of failing to start.
pub fn load_egl() -> Result<Egl, HeadlessGlError> {
    // SAFETY: libEGL.so.1 is the system's EGL loader, whose entry points match the EGL 1.5 API
    // the instance declares.
    unsafe { Egl::load_required_from_filename(EGL_LIBRARY) }.map_err(|error| {
        HeadlessGlError::ContextUnavailable(format!("loading {EGL_LIBRARY}: {error}"))
    })
}

/// Loads GL entry points through `eglGetProcAddress`; they stay valid while `egl` is loaded.
///
/// # Safety
///
/// A context of `egl` must be current on this thread.
#[must_use]
pub unsafe fn load_gl(egl: &Egl) -> glow::Context {
    // SAFETY: guaranteed by the caller; every pointer comes from eglGetProcAddress for that
    // name or is null.
    unsafe {
        glow::Context::from_loader_function(|name| {
            egl.get_proc_address(name)
                .map_or(std::ptr::null(), |function| function as *const c_void)
        })
    }
}

/// The DRM device file of the GPU behind `display`, its render node when the driver names one;
/// `None` when the driver does not say.
#[must_use]
pub fn display_drm_node(egl: &Egl, display: khronos_egl::Display) -> Option<DrmNode> {
    // SAFETY: the type is eglQueryDisplayAttribEXT's.
    let query_display: QueryDisplayAttrib =
        unsafe { extension_function(egl, "eglQueryDisplayAttribEXT") }?;
    let mut device: khronos_egl::Attrib = 0;
    // SAFETY: the function is eglQueryDisplayAttribEXT, and `device` outlives the call.
    if unsafe { query_display(display.as_ptr(), DEVICE_EXT, &raw mut device) } != khronos_egl::TRUE
        || device == 0
    {
        return None;
    }
    let device = device as *mut c_void;
    let [render_node, device_file] = device_files(egl, device)?;
    render_node.or(device_file).map(DrmNode)
}

/// The render node and the device file EGL names for `device`, either missing when the driver
/// does not say; `None` without the query.
fn device_files(egl: &Egl, device: *mut c_void) -> Option<[Option<PathBuf>; 2]> {
    // SAFETY: the type is eglQueryDeviceStringEXT's.
    let query_string: QueryDeviceString =
        unsafe { extension_function(egl, "eglQueryDeviceStringEXT") }?;
    let file = |name| {
        // SAFETY: the function is eglQueryDeviceStringEXT on a device EGL listed; it returns
        // null or a string EGL keeps.
        let text = unsafe { query_string(device, name) };
        // SAFETY: a non-null result is a NUL-terminated string EGL keeps for the device.
        (!text.is_null()).then(|| {
            PathBuf::from(
                unsafe { CStr::from_ptr(text) }
                    .to_string_lossy()
                    .into_owned(),
            )
        })
    };
    Some([file(DRM_RENDER_NODE_FILE_EXT), file(DRM_DEVICE_FILE_EXT)])
}

/// The EGL display of the device whose render node or device file is `node`.
fn device_display(egl: &Egl, node: &DrmNode) -> Result<khronos_egl::Display, HeadlessGlError> {
    let unavailable = |reason: String| HeadlessGlError::ContextUnavailable(reason);
    // SAFETY: the type is eglQueryDevicesEXT's.
    let query_devices: QueryDevices = unsafe { extension_function(egl, "eglQueryDevicesEXT") }
        .ok_or_else(|| {
            unavailable("EGL lists no devices: it lacks EGL_EXT_device_enumeration".to_owned())
        })?;
    let mut devices = [std::ptr::null_mut::<c_void>(); DEVICES_MAX];
    let mut count: khronos_egl::Int = 0;
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_possible_wrap,
        reason = "DEVICES_MAX is small"
    )]
    let capacity = DEVICES_MAX as khronos_egl::Int;
    // SAFETY: the function is eglQueryDevicesEXT, and both buffers outlive the call.
    if unsafe { query_devices(capacity, devices.as_mut_ptr(), &raw mut count) } != khronos_egl::TRUE
    {
        return Err(unavailable("listing the EGL devices failed".to_owned()));
    }
    let listed = usize::try_from(count).unwrap_or(0).min(DEVICES_MAX);
    let device = devices[..listed]
        .iter()
        .copied()
        .find(|&device| {
            device_files(egl, device)
                .is_some_and(|files| files.iter().flatten().any(|file| file == node.path()))
        })
        .ok_or_else(|| unavailable(format!("no EGL device is {}", node.path().display())))?;
    // SAFETY: the device platform takes a device EGL listed as its native display.
    unsafe { egl.get_platform_display(PLATFORM_DEVICE_EXT, device, &[khronos_egl::ATTRIB_NONE]) }
        .map_err(|error| {
            unavailable(format!(
                "opening the EGL display of {}: {error}",
                node.path().display()
            ))
        })
}

/// Mesa's surfaceless EGL display, which needs no native display; one per process.
pub fn surfaceless_display(egl: &Egl) -> Result<khronos_egl::Display, HeadlessGlError> {
    // SAFETY: the surfaceless platform takes no native display.
    unsafe {
        egl.get_platform_display(
            PLATFORM_SURFACELESS_MESA,
            khronos_egl::DEFAULT_DISPLAY,
            &[khronos_egl::ATTRIB_NONE],
        )
    }
    .map_err(|error| {
        HeadlessGlError::ContextUnavailable(format!("opening the surfaceless EGL display: {error}"))
    })
}

/// The EGL extension function `name`, as type `F`; `None` when EGL lacks it.
///
/// # Safety
///
/// `F` must be the function pointer type of the extension function's C signature.
#[must_use]
pub unsafe fn extension_function<F: Copy>(egl: &Egl, name: &str) -> Option<F> {
    const { assert!(size_of::<F>() == size_of::<extern "system" fn()>()) };
    let function = egl.get_proc_address(name)?;
    // SAFETY: guaranteed by the caller.
    Some(unsafe { std::mem::transmute_copy::<extern "system" fn(), F>(&function) })
}

/// Whether `display`'s EGL implementation names `extension` among its extensions.
#[must_use]
pub fn display_has_extension(egl: &Egl, display: khronos_egl::Display, extension: &str) -> bool {
    egl.query_string(Some(display), khronos_egl::EXTENSIONS)
        .is_ok_and(|extensions| {
            extensions
                .to_string_lossy()
                .split_ascii_whitespace()
                .any(|name| name == extension)
        })
}

/// An OpenGL 4.3 core context with no surface on an EGL display, sharing no objects with any
/// other context. It leaves the display to its owner.
pub struct SurfacelessContext {
    display: khronos_egl::Display,
    context: khronos_egl::Context,
}

impl SurfacelessContext {
    /// Initializes `display`, which its owner may have initialized already, and creates the
    /// context, not current.
    pub fn new(egl: &Egl, display: khronos_egl::Display) -> Result<Self, HeadlessGlError> {
        let unavailable = |what: &str, error: khronos_egl::Error| {
            HeadlessGlError::ContextUnavailable(format!("{what}: {error}"))
        };
        egl.initialize(display)
            .map_err(|error| unavailable("initializing EGL", error))?;
        if !display_has_extension(egl, display, SURFACELESS_CONTEXT_EXTENSION) {
            return Err(HeadlessGlError::ContextUnavailable(format!(
                "the EGL display lacks {SURFACELESS_CONTEXT_EXTENSION}"
            )));
        }
        egl.bind_api(khronos_egl::OPENGL_API)
            .map_err(|error| unavailable("selecting desktop OpenGL", error))?;
        // A surface type of 0 matches every configuration, since the context draws into
        // framebuffer objects only.
        let config = egl
            .choose_first_config(
                display,
                &[
                    khronos_egl::RENDERABLE_TYPE,
                    khronos_egl::OPENGL_BIT,
                    khronos_egl::SURFACE_TYPE,
                    0,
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
        Ok(Self { display, context })
    }

    /// Makes the context current on this thread, with no surface, first selecting desktop OpenGL
    /// as this thread's EGL API, which `eglGetCurrentContext` and releasing the context follow.
    pub fn make_current(&self, egl: &Egl) -> Result<(), HeadlessGlError> {
        egl.bind_api(khronos_egl::OPENGL_API).map_err(|error| {
            HeadlessGlError::ContextUnavailable(format!("selecting desktop OpenGL: {error}"))
        })?;
        egl.make_current(self.display, None, None, Some(self.context))
            .map_err(|error| {
                HeadlessGlError::ContextUnavailable(format!("making the context current: {error}"))
            })
    }

    #[must_use]
    pub const fn display(&self) -> khronos_egl::Display {
        self.display
    }

    #[must_use]
    pub const fn context(&self) -> khronos_egl::Context {
        self.context
    }

    /// Releases the context from this thread, when current there, and destroys it.
    pub fn destroy(self, egl: &Egl) {
        if egl.get_current_context() == Some(self.context) {
            let _ = egl.make_current(self.display, None, None, None);
        }
        let _ = egl.destroy_context(self.display, self.context);
    }
}

/// An OpenGL 4.3 core context with no window or surface, on Mesa's surfaceless EGL platform or
/// on a given GPU's EGL device.
///
/// The context is current on the creating thread for the value's lifetime.
pub struct HeadlessGl {
    egl: Egl,
    context: Option<SurfacelessContext>,
    gl: glow::Context,
}

impl HeadlessGl {
    /// Creates the context on the surfaceless platform and makes it current on this thread.
    pub fn new() -> Result<Self, HeadlessGlError> {
        let egl = load_egl()?;
        let display = surfaceless_display(&egl)?;
        Self::on_display(egl, display)
    }

    /// Creates the context on the EGL device whose render node or device file is `node`, and
    /// makes it current on this thread.
    pub fn on_device(node: &DrmNode) -> Result<Self, HeadlessGlError> {
        let egl = load_egl()?;
        let display = device_display(&egl, node)?;
        Self::on_display(egl, display)
    }

    fn on_display(egl: Egl, display: khronos_egl::Display) -> Result<Self, HeadlessGlError> {
        let terminating_display = DropGuard::new(display, |display| {
            let _ = egl.terminate(display);
        });
        let context = SurfacelessContext::new(&egl, display)?;
        if let Err(error) = context.make_current(&egl) {
            context.destroy(&egl);
            return Err(error);
        }
        // SAFETY: the context is current on this thread.
        let gl = unsafe { load_gl(&egl) };
        DropGuard::dismiss(terminating_display);
        Ok(Self {
            egl,
            context: Some(context),
            gl,
        })
    }

    #[must_use]
    pub fn gl(&self) -> &glow::Context {
        &self.gl
    }

    #[must_use]
    pub const fn egl(&self) -> &Egl {
        &self.egl
    }
}

impl Drop for HeadlessGl {
    fn drop(&mut self) {
        if let Some(context) = self.context.take() {
            let display = context.display();
            context.destroy(&self.egl);
            let _ = self.egl.terminate(display);
        }
    }
}

/// `glTextureView`, core since OpenGL 4.3, which glow does not wrap.
#[derive(Clone, Copy)]
pub struct TextureViewFunction(TextureViewFn);

type TextureViewFn = unsafe extern "system" fn(u32, u32, u32, u32, u32, u32, u32, u32);

impl TextureViewFunction {
    /// The function of a context of `egl`; `None` when the driver lacks it.
    #[must_use]
    pub fn load(egl: &Egl) -> Option<Self> {
        // SAFETY: `TextureViewFn` is `glTextureView`'s C signature.
        unsafe { extension_function::<TextureViewFn>(egl, "glTextureView") }.map(Self)
    }

    /// An RGBA8 texture of `width × height` with immutable storage and an `SRGB8_ALPHA8` view of
    /// it, filtered by `NEAREST` and clamped to its edges.
    ///
    /// # Safety
    ///
    /// The context this function was loaded for must be current, with no texture bound to
    /// `GL_TEXTURE_2D` that the caller relies on.
    pub unsafe fn srgb_viewed_texture(
        self,
        gl: &glow::Context,
        width: i32,
        height: i32,
    ) -> Result<SrgbViewedTexture, String> {
        // SAFETY: guaranteed by the caller; both textures are deleted on failure.
        unsafe {
            let texture = gl.create_texture()?;
            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            gl.tex_storage_2d(glow::TEXTURE_2D, 1, glow::RGBA8, width, height);
            for (parameter, value) in [
                (glow::TEXTURE_MIN_FILTER, glow::NEAREST),
                (glow::TEXTURE_MAG_FILTER, glow::NEAREST),
                (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
                (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
            ] {
                #[expect(clippy::cast_possible_wrap, reason = "GL enums fit in i32")]
                gl.tex_parameter_i32(glow::TEXTURE_2D, parameter, value as i32);
            }
            gl.bind_texture(glow::TEXTURE_2D, None);
            let view = match gl.create_texture() {
                Ok(view) => view,
                Err(error) => {
                    gl.delete_texture(texture);
                    return Err(error);
                }
            };
            // A view's name must come from glGenTextures and never have been bound.
            (self.0)(
                view.0.get(),
                glow::TEXTURE_2D,
                texture.0.get(),
                glow::SRGB8_ALPHA8,
                0,
                1,
                0,
                1,
            );
            let error = gl.get_error();
            if error != glow::NO_ERROR {
                gl.delete_texture(view);
                gl.delete_texture(texture);
                return Err(format!("the driver refused an sRGB view ({error:#x})"));
            }
            Ok(SrgbViewedTexture { texture, view })
        }
    }
}

/// An RGBA8 texture and an `SRGB8_ALPHA8` view of its storage. A framebuffer with the view
/// attached encodes what it draws with `GL_FRAMEBUFFER_SRGB` enabled, as an sRGB attachment
/// does, while the texture keeps those bytes as RGBA8 for exporting and reading back.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SrgbViewedTexture {
    pub texture: glow::Texture,
    pub view: glow::Texture,
}

impl SrgbViewedTexture {
    /// Frees the view and the texture; their context must be current.
    pub fn delete(self, gl: &glow::Context) {
        // SAFETY: the textures were created in the current context and are deleted once.
        unsafe {
            gl.delete_texture(self.view);
            gl.delete_texture(self.texture);
        }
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
