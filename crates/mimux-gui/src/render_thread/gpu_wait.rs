//! How the render thread hands off what its context drew before a frame leaves the thread.
//!
//! Mesa attaches the fence of a context's commands to the DMABUFs they write, and GTK's import of
//! a DMABUF waits for that fence on the GPU, so on Mesa the thread only flushes its commands: the
//! frame reaches GTK while the GPU still draws it, as `GtkGLArea`'s fenced textures did. So that
//! the thread queues no more frames than the GPU draws, it fences each flushed frame and waits for
//! that fence before it draws the next one, which a frame after a pause finds long signaled. Other
//! drivers, NVIDIA's among them, need not attach such a fence, so there the thread waits for the
//! GPU to finish. Where the EGL display has `EGL_ANDROID_native_fence_sync`, it sleeps in `poll`
//! on the fence's sync file: NVIDIA's `glClientWaitSync` keeps a CPU core busy for the whole
//! wait, about a millisecond a frame on the desktop where it was measured. Without the extension,
//! or once a native fence fails, it waits in `glClientWaitSync`.

use std::{
    os::fd::{FromRawFd as _, OwnedFd},
    time::{Duration, Instant},
};

use glow::HasContext as _;
use mimux_gui::headless_gl;
use rustix::event::{PollFd, PollFlags, Timespec};

use super::{context::CanvasContext, dmabuf::egl_error};

const NATIVE_FENCE_EXTENSION: &str = "EGL_ANDROID_native_fence_sync";
/// `EGL_SYNC_NATIVE_FENCE_ANDROID`.
const SYNC_NATIVE_FENCE_ANDROID: khronos_egl::Enum = 0x3144;
/// `EGL_SYNC_NATIVE_FENCE_FD_ANDROID`.
const SYNC_NATIVE_FENCE_FD_ANDROID: khronos_egl::Int = 0x3145;
/// `EGL_NO_NATIVE_FENCE_FD_ANDROID`, which asks for a fence after the context's commands.
const NO_NATIVE_FENCE_FD_ANDROID: khronos_egl::Int = -1;
/// Bounds how often a signal may interrupt the poll before the wait gives up.
const POLL_INTERRUPTIONS_MAX: u32 = 16;

type CreateSync = unsafe extern "system" fn(
    khronos_egl::EGLDisplay,
    khronos_egl::Enum,
    *const khronos_egl::Int,
) -> khronos_egl::EGLSync;
type DestroySync = unsafe extern "system" fn(
    khronos_egl::EGLDisplay,
    khronos_egl::EGLSync,
) -> khronos_egl::Boolean;
type DupNativeFenceFd =
    unsafe extern "system" fn(khronos_egl::EGLDisplay, khronos_egl::EGLSync) -> khronos_egl::Int;

/// How the render thread hands off what its context drew.
pub(super) struct GpuWait(Handoff);

enum Handoff {
    /// The driver fences the DMABUFs the context draws into, so a flush suffices; the fence of
    /// the last flushed frame until the next draw waits for it.
    Flush {
        in_flight: Option<glow::NativeFence>,
    },
    /// The thread waits for the GPU, with the native fence functions until a native fence
    /// failed.
    Finish { native: Option<NativeFence> },
}

impl GpuWait {
    pub(super) fn new(context: &CanvasContext) -> Self {
        let vendor = context
            .egl()
            .query_string(Some(context.display()), khronos_egl::VENDOR);
        if vendor.is_ok_and(|vendor| fences_shared_buffers(&vendor.to_string_lossy())) {
            return Self(Handoff::Flush { in_flight: None });
        }
        Self(Handoff::Finish {
            native: NativeFence::new(context),
        })
    }

    /// Hands off what `context` drew: flushes it, or waits at most `wait_max` for the GPU to
    /// finish it; whether GTK may read the frame from now on.
    ///
    /// # Safety
    ///
    /// `context` must be current on this thread, and `gl` its entry points.
    pub(super) unsafe fn finish(
        &mut self,
        context: &CanvasContext,
        gl: &glow::Context,
        wait_max: Duration,
    ) -> bool {
        let native = match &mut self.0 {
            Handoff::Flush { in_flight } => {
                // SAFETY: guaranteed by the caller; a fence left in flight belongs to the context.
                unsafe {
                    if let Some(fence) = in_flight.take() {
                        gl.delete_sync(fence);
                    }
                    *in_flight = gl.fence_sync(glow::SYNC_GPU_COMMANDS_COMPLETE, 0).ok();
                    gl.flush();
                }
                return true;
            }
            Handoff::Finish { native } => native,
        };
        if let Some(fence) = *native {
            // SAFETY: guaranteed by the caller.
            match unsafe { fence.wait(context, gl, wait_max) } {
                Ok(finished) => return finished,
                Err(reason) => {
                    eprintln!(
                        "the render thread waits for the GPU in glClientWaitSync from now on: {reason}"
                    );
                    *native = None;
                }
            }
        }
        // SAFETY: guaranteed by the caller.
        unsafe { client_wait(gl, wait_max) }
    }
}

impl GpuWait {
    /// Waits, at most `wait_max`, for the GPU to finish the last frame handed off without
    /// waiting, before the next one draws; whether it did.
    ///
    /// # Safety
    ///
    /// `gl`'s context must be current on this thread, the one this wait handed frames off in.
    pub(super) unsafe fn finish_previous(
        &mut self,
        gl: &glow::Context,
        wait_max: Duration,
    ) -> bool {
        let Handoff::Flush { in_flight } = &mut self.0 else {
            return true;
        };
        let Some(fence) = in_flight.take() else {
            return true;
        };
        let timeout_ns = i32::try_from(wait_max.as_nanos()).unwrap_or(i32::MAX);
        // SAFETY: guaranteed by the caller; the fence belongs to the context, and is deleted once.
        unsafe {
            let status = gl.client_wait_sync(fence, 0, timeout_ns);
            gl.delete_sync(fence);
            status == glow::ALREADY_SIGNALED || status == glow::CONDITION_SATISFIED
        }
    }
}

/// Whether the EGL driver named `vendor` attaches its commands' fences to the DMABUFs they write.
fn fences_shared_buffers(vendor: &str) -> bool {
    vendor.starts_with("Mesa")
}

/// The functions of `EGL_ANDROID_native_fence_sync` and the `EGL_KHR_fence_sync` it extends.
#[derive(Clone, Copy)]
struct NativeFence {
    create: CreateSync,
    destroy: DestroySync,
    dup: DupNativeFenceFd,
}

impl NativeFence {
    /// The functions of `context`'s display; `None` when it lacks them.
    fn new(context: &CanvasContext) -> Option<Self> {
        let egl = context.egl();
        if !headless_gl::display_has_extension(egl, context.display(), NATIVE_FENCE_EXTENSION) {
            return None;
        }
        // SAFETY: the types are the extensions' functions'.
        unsafe {
            Some(Self {
                create: headless_gl::extension_function(egl, "eglCreateSyncKHR")?,
                destroy: headless_gl::extension_function(egl, "eglDestroySyncKHR")?,
                dup: headless_gl::extension_function(egl, "eglDupNativeFenceFDANDROID")?,
            })
        }
    }

    /// Fences what `context` drew so far and sleeps until the fence signals, at most
    /// `wait_max`; whether it signaled, or why the fence failed.
    ///
    /// # Safety
    ///
    /// `context` must be current on this thread, and `gl` its entry points.
    unsafe fn wait(
        self,
        context: &CanvasContext,
        gl: &glow::Context,
        wait_max: Duration,
    ) -> Result<bool, String> {
        let display = context.display().as_ptr();
        let attributes = [
            SYNC_NATIVE_FENCE_FD_ANDROID,
            NO_NATIVE_FENCE_FD_ANDROID,
            khronos_egl::NONE,
        ];
        // SAFETY: the function is eglCreateSyncKHR on the current context's display, with an
        // attribute list ended by EGL_NONE.
        let sync =
            unsafe { (self.create)(display, SYNC_NATIVE_FENCE_ANDROID, attributes.as_ptr()) };
        if sync.is_null() {
            return Err(format!(
                "creating a native fence failed: {}",
                egl_error(context.egl())
            ));
        }
        // SAFETY: the context is current. The fence has a file only once it reached the driver.
        unsafe { gl.flush() };
        // SAFETY: the function is eglDupNativeFenceFDANDROID on a native fence of the display.
        let fd = unsafe { (self.dup)(display, sync) };
        let dup_failure = (fd < 0).then(|| egl_error(context.egl()));
        // SAFETY: the function is eglDestroySyncKHR on a sync of the display, destroyed once; the
        // file stays open.
        unsafe { (self.destroy)(display, sync) };
        if let Some(failure) = dup_failure {
            return Err(format!("the native fence gave no file: {failure}"));
        }
        // SAFETY: eglDupNativeFenceFDANDROID opened the file for the caller.
        let fence = unsafe { OwnedFd::from_raw_fd(fd) };
        signaled_within(&fence, wait_max)
    }
}

/// Whether the sync file `fence` signals within `wait_max`, sleeping until it does.
fn signaled_within(fence: &OwnedFd, wait_max: Duration) -> Result<bool, String> {
    let deadline = Instant::now() + wait_max;
    for _ in 0..=POLL_INTERRUPTIONS_MAX {
        let left = deadline.saturating_duration_since(Instant::now());
        let timeout = Timespec::try_from(left)
            .map_err(|_| format!("{left:?} does not fit in a poll timeout"))?;
        let mut polled = [PollFd::new(fence, PollFlags::IN)];
        match rustix::event::poll(&mut polled, Some(&timeout)) {
            Ok(0) => return Ok(false),
            Ok(_) => return Ok(polled[0].revents().contains(PollFlags::IN)),
            Err(rustix::io::Errno::INTR) => {}
            Err(error) => return Err(format!("polling the native fence failed: {error}")),
        }
    }
    Err(format!(
        "signals interrupted the wait for the native fence {POLL_INTERRUPTIONS_MAX} times"
    ))
}

/// Fences what the current context drew and waits for it in `glClientWaitSync`, at most
/// `wait_max`, or in `glFinish` when the fence fails; whether the GPU finished.
///
/// # Safety
///
/// `gl`'s context must be current on this thread.
unsafe fn client_wait(gl: &glow::Context, wait_max: Duration) -> bool {
    let timeout_ns = i32::try_from(wait_max.as_nanos()).unwrap_or(i32::MAX);
    // SAFETY: guaranteed by the caller.
    unsafe {
        if let Ok(fence) = gl.fence_sync(glow::SYNC_GPU_COMMANDS_COMPLETE, 0) {
            let status = gl.client_wait_sync(fence, glow::SYNC_FLUSH_COMMANDS_BIT, timeout_ns);
            gl.delete_sync(fence);
            status == glow::ALREADY_SIGNALED || status == glow::CONDITION_SATISFIED
        } else {
            gl.finish();
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_mesa_counts_as_fencing_shared_buffers() {
        assert!(fences_shared_buffers("Mesa Project"));
        assert!(!fences_shared_buffers("NVIDIA"));
    }
}
