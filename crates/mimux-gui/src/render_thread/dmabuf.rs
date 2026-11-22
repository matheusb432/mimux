//! Exports a frame's texture as a DMABUF through `EGL_MESA_image_dma_buf_export`, and describes
//! it to GTK through `GdkDmabufTextureBuilder`.

use std::{
    ffi::{c_int, c_void},
    mem::DropGuard,
    os::fd::{FromRawFd as _, OwnedFd, RawFd},
};

use gtk4::gdk;
use mimux_gui::headless_gl::{self, Egl};

use super::{context::CanvasContext, exchange::FrameOpacity};

const EXPORT_EXTENSION: &str = "EGL_MESA_image_dma_buf_export";
/// The planes a DMABUF has at most, as GDK takes them.
const PLANES_MAX: usize = 4;

type ExportQuery = unsafe extern "system" fn(
    khronos_egl::EGLDisplay,
    khronos_egl::EGLImage,
    *mut c_int,
    *mut c_int,
    *mut u64,
) -> khronos_egl::Boolean;
type Export = unsafe extern "system" fn(
    khronos_egl::EGLDisplay,
    khronos_egl::EGLImage,
    *mut c_int,
    *mut khronos_egl::Int,
    *mut khronos_egl::Int,
) -> khronos_egl::Boolean;

/// The driver's export functions.
#[derive(Clone, Copy)]
pub(super) struct DmabufExport {
    query: ExportQuery,
    export: Export,
}

impl DmabufExport {
    /// The export functions of `context`'s display; the reason when it lacks them.
    pub(super) fn new(context: &CanvasContext) -> Result<Self, String> {
        let egl = context.egl();
        if !headless_gl::display_has_extension(egl, context.display(), EXPORT_EXTENSION) {
            return Err(format!("the EGL display lacks {EXPORT_EXTENSION}"));
        }
        // SAFETY: the types are the extension's functions'.
        let functions = unsafe {
            headless_gl::extension_function(egl, "eglExportDMABUFImageQueryMESA").zip(
                headless_gl::extension_function(egl, "eglExportDMABUFImageMESA"),
            )
        };
        let (query, export) = functions
            .ok_or_else(|| format!("EGL names {EXPORT_EXTENSION} without its functions"))?;
        Ok(Self { query, export })
    }

    /// Exports `texture` as a DMABUF that shows what it holds from then on.
    ///
    /// # Safety
    ///
    /// `texture` must be a 2D texture of `context` with its storage allocated.
    pub(super) unsafe fn export(
        self,
        context: &CanvasContext,
        texture: glow::Texture,
    ) -> Result<ExportedTexture, String> {
        let (egl, display) = (context.egl(), context.display());
        // SAFETY: EGL takes a GL texture's name as its client buffer.
        let buffer =
            unsafe { khronos_egl::ClientBuffer::from_ptr(texture.0.get() as usize as *mut c_void) };
        let image = egl
            .create_image(
                display,
                context.context(),
                khronos_egl::GL_TEXTURE_2D as khronos_egl::Enum,
                buffer,
                &[khronos_egl::ATTRIB_NONE],
            )
            .map_err(|error| {
                format!("making an EGL image of the frame's texture failed: {error}")
            })?;
        let destroying = DropGuard::new(image, |image| {
            let _ = egl.destroy_image(display, image);
        });
        let mut fourcc: c_int = 0;
        let mut plane_count: c_int = 0;
        // SAFETY: the function is the extension's query, on an image of the display; the
        // outputs outlive the call, and a null modifier list asks for none.
        let queried = unsafe {
            (self.query)(
                display.as_ptr(),
                image.as_ptr(),
                &raw mut fourcc,
                &raw mut plane_count,
                std::ptr::null_mut(),
            )
        };
        if queried != khronos_egl::TRUE {
            return Err(format!(
                "querying the frame's DMABUF failed: {}",
                egl_error(egl)
            ));
        }
        let plane_count = plane_count_from_driver(plane_count)?;
        let mut modifiers = [0_u64; PLANES_MAX];
        // SAFETY: as above, with a modifier list of a slot for each plane the driver reported.
        let queried = unsafe {
            (self.query)(
                display.as_ptr(),
                image.as_ptr(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                modifiers.as_mut_ptr(),
            )
        };
        if queried != khronos_egl::TRUE {
            return Err(format!(
                "querying the frame's DMABUF modifier failed: {}",
                egl_error(egl)
            ));
        }
        let mut fds: [c_int; PLANES_MAX] = [-1; PLANES_MAX];
        let mut strides: [khronos_egl::Int; PLANES_MAX] = [0; PLANES_MAX];
        let mut offsets: [khronos_egl::Int; PLANES_MAX] = [0; PLANES_MAX];
        // SAFETY: the function is the extension's export, on an image of the display, with a
        // slot in each list for each plane the driver reported.
        let exported = unsafe {
            (self.export)(
                display.as_ptr(),
                image.as_ptr(),
                fds.as_mut_ptr(),
                strides.as_mut_ptr(),
                offsets.as_mut_ptr(),
            )
        };
        // SAFETY: on success the driver opened the planes' descriptors for the caller.
        let owned = unsafe { take_descriptors(&fds[..plane_count]) };
        if exported != khronos_egl::TRUE {
            return Err(format!(
                "exporting the frame's DMABUF failed: {}",
                egl_error(egl)
            ));
        }
        let descriptors = owned?;
        let planes = (0..plane_count)
            .map(|index| {
                Ok(DmabufPlane {
                    fd: fds[index],
                    stride: u32::try_from(strides[index])
                        .map_err(|_| "the driver gave a plane a negative stride".to_owned())?,
                    offset: u32::try_from(offsets[index])
                        .map_err(|_| "the driver gave a plane a negative offset".to_owned())?,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        Ok(ExportedTexture {
            image: DropGuard::dismiss(destroying),
            dmabuf: std::sync::Arc::new(Dmabuf {
                #[expect(
                    clippy::cast_sign_loss,
                    reason = "a fourcc is four bytes, not a number"
                )]
                fourcc: fourcc as u32,
                modifier: modifiers[0],
                planes,
                _descriptors: descriptors,
            }),
        })
    }
}

/// A texture's EGL image and the DMABUF exported from it.
pub(super) struct ExportedTexture {
    image: khronos_egl::Image,
    pub(super) dmabuf: std::sync::Arc<Dmabuf>,
}

impl ExportedTexture {
    /// Destroys the EGL image; the DMABUF stays valid while anyone holds it.
    pub(super) fn destroy(self, egl: &Egl, display: khronos_egl::Display) {
        let _ = egl.destroy_image(display, self.image);
    }
}

/// A DMABUF's layout and its open descriptors, which close when it drops.
pub(crate) struct Dmabuf {
    fourcc: u32,
    modifier: u64,
    planes: Vec<DmabufPlane>,
    _descriptors: Vec<OwnedFd>,
}

struct DmabufPlane {
    fd: RawFd,
    stride: u32,
    offset: u32,
}

impl Dmabuf {
    /// Describes the DMABUF to GTK as a premultiplied texture of `width` by `height`, without
    /// its alpha channel when `opacity` is opaque.
    ///
    /// # Safety
    ///
    /// The DMABUF must outlive the texture the builder builds, which its release function can
    /// ensure by holding it.
    pub(crate) unsafe fn builder(
        &self,
        display: &gdk::Display,
        width: u32,
        height: u32,
        opacity: FrameOpacity,
    ) -> gdk::DmabufTextureBuilder {
        let fourcc = match opacity {
            FrameOpacity::Opaque => fourcc_without_alpha(self.fourcc),
            FrameOpacity::Translucent => self.fourcc,
        };
        #[expect(
            clippy::cast_possible_truncation,
            reason = "a DMABUF has at most four planes"
        )]
        let mut builder = gdk::DmabufTextureBuilder::new()
            .set_display(display)
            .set_width(width)
            .set_height(height)
            .set_fourcc(fourcc)
            .set_modifier(self.modifier)
            .set_premultiplied(true)
            .set_n_planes(self.planes.len() as u32);
        for (index, plane) in (0_u32..).zip(&self.planes) {
            // SAFETY: the descriptor stays open while the DMABUF lives, which the caller keeps
            // alive for the texture's life.
            builder = unsafe { builder.set_fd(index, plane.fd) }
                .set_stride(index, plane.stride)
                .set_offset(index, plane.offset);
        }
        builder
    }

    /// The format and modifier, as a log names them.
    pub(crate) fn describe(&self) -> String {
        let fourcc: String = self
            .fourcc
            .to_le_bytes()
            .iter()
            .map(|&byte| char::from(byte))
            .collect();
        format!(
            "{fourcc} with modifier {:#018x} in {} plane{}",
            self.modifier,
            self.planes.len(),
            if self.planes.len() == 1 { "" } else { "s" }
        )
    }
}

/// The planes the driver reported, which GDK takes from one to [`PLANES_MAX`].
fn plane_count_from_driver(count: c_int) -> Result<usize, String> {
    usize::try_from(count)
        .ok()
        .filter(|count| (1..=PLANES_MAX).contains(count))
        .ok_or_else(|| format!("the frame's DMABUF has {count} planes"))
}

/// Owns each distinct descriptor in `fds`, failing when one is missing; the descriptors owned
/// so far close then.
///
/// # Safety
///
/// Each non-negative descriptor must be open and owned by no one else.
unsafe fn take_descriptors(fds: &[RawFd]) -> Result<Vec<OwnedFd>, String> {
    let mut owned: Vec<OwnedFd> = Vec::with_capacity(fds.len());
    let mut taken: Vec<RawFd> = Vec::with_capacity(fds.len());
    let mut missing = false;
    for &fd in fds {
        if fd < 0 {
            missing = true;
        } else if !taken.contains(&fd) {
            taken.push(fd);
            // SAFETY: guaranteed by the caller, and each descriptor is owned once.
            owned.push(unsafe { OwnedFd::from_raw_fd(fd) });
        }
    }
    if missing {
        return Err("the driver exported a plane without a descriptor".to_owned());
    }
    Ok(owned)
}

/// The DRM format with the same layout as `fourcc` whose alpha bits are padding, or `fourcc` when
/// it has no such twin.
fn fourcc_without_alpha(fourcc: u32) -> u32 {
    let padded: &[u8; 4] = match &fourcc.to_le_bytes() {
        b"AB24" => b"XB24",
        b"AR24" => b"XR24",
        b"AB30" => b"XB30",
        b"AR30" => b"XR30",
        b"AB4H" => b"XB4H",
        b"AR4H" => b"XR4H",
        _ => return fourcc,
    };
    u32::from_le_bytes(*padded)
}

pub(super) fn egl_error(egl: &Egl) -> String {
    egl.get_error()
        .map_or_else(|| "EGL gave no error".to_owned(), |error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gdk_takes_one_to_four_planes() {
        assert_eq!(plane_count_from_driver(1), Ok(1));
        assert_eq!(plane_count_from_driver(4), Ok(4));
        assert!(plane_count_from_driver(0).is_err());
        assert!(plane_count_from_driver(5).is_err());
        assert!(plane_count_from_driver(-1).is_err());
    }

    #[test]
    fn opaque_frames_name_the_format_whose_alpha_is_padding() {
        let fourcc = |name: &[u8; 4]| u32::from_le_bytes(*name);
        assert_eq!(fourcc_without_alpha(fourcc(b"AB24")), fourcc(b"XB24"));
        assert_eq!(fourcc_without_alpha(fourcc(b"AR30")), fourcc(b"XR30"));
        assert_eq!(fourcc_without_alpha(fourcc(b"XB24")), fourcc(b"XB24"));
        assert_eq!(fourcc_without_alpha(fourcc(b"NV12")), fourcc(b"NV12"));
    }
}
