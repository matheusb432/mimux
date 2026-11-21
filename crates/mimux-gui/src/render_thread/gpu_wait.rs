//! Waits for the GPU to finish what the render thread's context drew, before a frame leaves the
//! thread. Where the EGL display has `EGL_ANDROID_native_fence_sync`, the thread sleeps in `poll`
//! on the fence's sync file: NVIDIA's `glClientWaitSync` keeps a CPU core busy for the whole wait,
//! about a millisecond a frame on the tower. Without the extension, or once a native fence fails,
//! the thread waits in `glClientWaitSync`.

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

/// How the render thread waits for the GPU.
pub(super) struct GpuWait {
    /// The native fence functions, until a native fence failed.
    native: Option<NativeFence>,
}

impl GpuWait {
    pub(super) fn new(context: &CanvasContext) -> Self {
        Self {
            native: NativeFence::new(context),
        }
    }

    /// Waits, at most `wait_max`, for the GPU to finish what `context` drew; whether it did.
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
        if let Some(native) = self.native {
            // SAFETY: guaranteed by the caller.
            match unsafe { native.wait(context, gl, wait_max) } {
                Ok(finished) => return finished,
                Err(reason) => {
                    eprintln!(
                        "the render thread waits for the GPU in glClientWaitSync from now on: {reason}"
                    );
                    self.native = None;
                }
            }
        }
        // SAFETY: guaranteed by the caller.
        unsafe { client_wait(gl, wait_max) }
    }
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
