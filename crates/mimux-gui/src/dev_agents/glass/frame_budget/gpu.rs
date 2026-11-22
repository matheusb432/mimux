//! The GPU's work for the window beyond the render thread's GL timestamps: how long each engine
//! worked for each DRM client of this process and of the compositor over the recording, from
//! [their usage statistics](crate::frame_probe::drm_clients), and the GPU's clock while it
//! recorded.
//!
//! The render thread owns the clients it [claimed](crate::frame_probe::drm_clients) as its
//! context started; this process's other clients are GTK's renderer's. A render thread whose
//! context opened no client of its own, as one on GDK's EGL display may, works through GTK's
//! clients, which then hold both.
//!
//! The compositor is the peer of the Wayland connection the window draws through, so the scene
//! measures the compositor the window runs in, not another of the same user.

use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::{c_int, c_void},
    os::fd::BorrowedFd,
    path::{Path, PathBuf},
    sync::mpsc,
    thread::JoinHandle,
    time::Duration,
};

use anyhow::Context as _;
use gtk4::{
    gdk,
    glib::{self, translate::ToGlibPtr as _},
    prelude::*,
};
use rustix::process::Pid;
use serde::Serialize;

use crate::frame_probe::drm_clients::{
    self, DrmClient, DrmClientKey, EngineUsage, ProcessDirectory,
};

/// The engines that draw, by the names the drivers give them: i915's, amdgpu's, and xe's.
const DRAWING_ENGINES: [&str; 3] = ["render", "gfx", "rcs"];
const FREQUENCY_SAMPLE_INTERVAL: Duration = Duration::from_millis(100);
/// Bounds the clock's samples, about an hour of them.
const FREQUENCY_SAMPLES_MAX: usize = 36_000;
/// The files that give a GPU's actual clock in MHz, under its `/sys/class/drm/cardN`: i915's, its
/// per-GT one, and xe's.
const FREQUENCY_FILES: [&str; 3] = [
    "gt_act_freq_mhz",
    "gt/gt0/rps_act_freq_mhz",
    "device/tile0/gt0/freq0/act_freq",
];
const PLATFORM_PROFILE: &str = "/sys/firmware/acpi/platform_profile";

#[link(name = "wayland-client")]
unsafe extern "C" {
    fn wl_display_get_fd(display: *mut c_void) -> c_int;
}

/// The compositor's process: the peer of the window's Wayland connection.
pub(super) fn compositor_pid(display: &gdk::Display) -> anyhow::Result<Pid> {
    let wayland = display
        .downcast_ref::<gdk4_wayland::WaylandDisplay>()
        .context("the window's display is not a Wayland display")?;
    // SAFETY: the display is a live GdkWaylandDisplay, which hands out its own wl_display.
    let connection =
        unsafe { gdk4_wayland::ffi::gdk_wayland_display_get_wl_display(wayland.to_glib_none().0) };
    anyhow::ensure!(!connection.is_null(), "GDK holds no Wayland connection");
    // SAFETY: `connection` is GDK's wl_display, which stays connected while the display lives.
    let descriptor = unsafe { wl_display_get_fd(connection.cast()) };
    anyhow::ensure!(descriptor >= 0, "the Wayland connection has no socket");
    // SAFETY: libwayland keeps the socket open while the connection lives, past this borrow.
    let socket = unsafe { BorrowedFd::borrow_raw(descriptor) };
    let credentials = rustix::net::sockopt::socket_peercred(socket)
        .context("reading the Wayland socket's peer credentials")?;
    Ok(credentials.pid)
}

/// The command a process runs, from its `comm`.
pub(super) fn process_command(pid: Pid) -> Option<String> {
    std::fs::read_to_string(ProcessDirectory::from_pid(pid).path().join("comm"))
        .ok()
        .map(|command| command.trim().to_owned())
}

/// The ACPI platform profile, such as `balanced`, where the firmware has one.
pub(super) fn platform_profile() -> Option<String> {
    std::fs::read_to_string(PLATFORM_PROFILE)
        .ok()
        .map(|profile| profile.trim().to_owned())
}

/// Who drew with a DRM client.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum ClientOwner {
    RenderThread,
    Gtk,
    Compositor,
}

/// The DRM clients at one moment, on `GLib`'s monotonic clock.
struct ClientsAt {
    at_us: i64,
    own: BTreeMap<DrmClientKey, DrmClient>,
    compositor: BTreeMap<DrmClientKey, DrmClient>,
}

/// The DRM clients' usage at the start of a recording and the GPU clock's sampling since.
pub(super) struct GpuWatch {
    compositor: Option<Pid>,
    start: ClientsAt,
    render_thread: Option<BTreeSet<DrmClientKey>>,
    frequency: Option<FrequencySampler>,
    problems: Vec<String>,
}

impl GpuWatch {
    /// Reads the clients' usage now and starts sampling the clock of the render thread's GPU.
    pub(super) fn start(compositor: Option<Pid>) -> Self {
        let mut problems = Vec::new();
        let start = read_clients(compositor, &mut problems);
        let render_thread = drm_clients::render_thread_clients();
        let pdev = render_thread
            .iter()
            .flatten()
            .chain(start.own.keys())
            .find_map(|key| key.pdev.clone());
        let frequency = pdev.and_then(|pdev| {
            let sampler = frequency_file(&pdev).map(FrequencySampler::start);
            if sampler.is_none() {
                problems.push(format!("no file gives the clock of the GPU at {pdev}"));
            }
            sampler
        });
        Self {
            compositor,
            start,
            render_thread,
            frequency,
            problems,
        }
    }

    /// Reads the clients' usage again and stops sampling the clock.
    pub(super) fn stop(mut self) -> GpuRecording {
        let end = read_clients(self.compositor, &mut self.problems);
        GpuRecording {
            start: self.start,
            end,
            render_thread: self.render_thread.unwrap_or_default(),
            frequency: self.frequency.and_then(FrequencySampler::stop),
            problems: self.problems,
        }
    }
}

/// The DRM clients' usage at the start and the end of a recording, and the GPU's clock.
pub(super) struct GpuRecording {
    start: ClientsAt,
    end: ClientsAt,
    render_thread: BTreeSet<DrmClientKey>,
    frequency: Option<FrequencyReport>,
    problems: Vec<String>,
}

impl GpuRecording {
    /// Each client's usage over the recording, which showed `frames`.
    pub(super) fn report(self, frames: Frames) -> GpuReport {
        let Self {
            start,
            end,
            render_thread,
            frequency,
            problems,
        } = self;
        let wall_us = u64::try_from(end.at_us - start.at_us).unwrap_or(0);
        let mut problems = problems;
        if end.own.is_empty() {
            problems.push(
                "no descriptor of this process shows DRM usage statistics, as with NVIDIA's driver"
                    .to_owned(),
            );
        }
        let own = end.own.values().map(|client| {
            let owner = if render_thread.contains(&client.key()) {
                ClientOwner::RenderThread
            } else {
                ClientOwner::Gtk
            };
            (owner, client, start.own.get(&client.key()))
        });
        let compositor = end.compositor.values().map(|client| {
            (
                ClientOwner::Compositor,
                client,
                start.compositor.get(&client.key()),
            )
        });
        let clients: Vec<ClientReport> = own
            .chain(compositor)
            .map(|(owner, end, start)| ClientReport::new(owner, (start, end), wall_us, frames))
            .collect();
        GpuReport {
            wall_us,
            render_thread_has_own_clients: !render_thread.is_empty(),
            busy_percent: OwnerBusy::new(&clients, wall_us),
            clients,
            frequency,
            problems,
        }
    }
}

fn read_clients(compositor: Option<Pid>, problems: &mut Vec<String>) -> ClientsAt {
    let at_us = glib::monotonic_time();
    let mut read = |process: ProcessDirectory| {
        process.drm_clients().unwrap_or_else(|error| {
            problems.push(format!(
                "reading {}/fdinfo failed: {error}",
                process.path().display()
            ));
            BTreeMap::new()
        })
    };
    ClientsAt {
        at_us,
        own: read(ProcessDirectory::own()),
        compositor: compositor.map_or_default(|pid| read(ProcessDirectory::from_pid(pid))),
    }
}

/// The frames the window and the terminal showed over the recording.
#[derive(Clone, Copy, Debug)]
pub(super) struct Frames {
    /// The window's presented frames.
    pub(super) window: usize,
    /// The render thread's draws of the terminal.
    pub(super) terminal: usize,
}

/// What the GPU did for the window over the recording.
#[derive(Debug, Serialize)]
pub(super) struct GpuReport {
    /// How long the clients' usage was measured over, in microseconds.
    pub(super) wall_us: u64,
    /// Whether the render thread opened DRM clients of its own; without, its GPU work counts in
    /// GTK's clients.
    pub(super) render_thread_has_own_clients: bool,
    pub(super) busy_percent: OwnerBusy,
    pub(super) clients: Vec<ClientReport>,
    pub(super) frequency: Option<FrequencyReport>,
    pub(super) problems: Vec<String>,
}

impl GpuReport {
    /// One clause for the run's log.
    pub(super) fn summary(&self) -> String {
        let busy = |percent: Option<f64>| {
            percent.map_or_else(|| "unknown".to_owned(), |percent| format!("{percent:.1}%"))
        };
        let clock = self
            .frequency
            .as_ref()
            .map_or_else(String::new, |frequency| {
                format!(", GPU clock mean {:.0} MHz", frequency.mean_mhz)
            });
        format!(
            "GPU drawing engine busy: render thread {}, GTK {}, compositor {}{clock}",
            busy(self.busy_percent.render_thread),
            busy(self.busy_percent.gtk),
            busy(self.busy_percent.compositor),
        )
    }
}

/// Each owner's drawing engine busy time over its clients, in percent of the recording; `None`
/// where no client of the owner reports a drawing engine's time, as NVIDIA's driver may not.
#[derive(Debug, Default, PartialEq, Serialize)]
pub(super) struct OwnerBusy {
    pub(super) render_thread: Option<f64>,
    pub(super) gtk: Option<f64>,
    pub(super) compositor: Option<f64>,
}

impl OwnerBusy {
    fn new(clients: &[ClientReport], wall_us: u64) -> Self {
        let owner = |owner: ClientOwner| {
            let busy: Vec<u64> = clients
                .iter()
                .filter(|client| client.owner == owner)
                .filter_map(|client| client.drawing_busy_us)
                .collect();
            (!busy.is_empty()).then(|| percent(busy.iter().sum(), wall_us))
        };
        Self {
            render_thread: owner(ClientOwner::RenderThread),
            gtk: owner(ClientOwner::Gtk),
            compositor: owner(ClientOwner::Compositor),
        }
    }
}

/// One DRM client's GPU time over the recording.
#[derive(Debug, PartialEq, Serialize)]
pub(super) struct ClientReport {
    pub(super) owner: ClientOwner,
    pub(super) driver: String,
    pub(super) pdev: Option<String>,
    pub(super) client_id: u64,
    /// Each engine's busy time for the client, in microseconds.
    pub(super) engines: BTreeMap<String, u64>,
    /// The drawing engine's busy time, in percent of the recording.
    pub(super) busy_percent: Option<f64>,
    /// The drawing engine's busy time per window frame presented, in microseconds.
    pub(super) busy_us_per_window_frame: Option<f64>,
    /// The drawing engine's busy time per terminal frame the render thread drew, in microseconds.
    pub(super) busy_us_per_terminal_frame: Option<f64>,
    #[serde(skip)]
    drawing_busy_us: Option<u64>,
}

impl ClientReport {
    /// The client's usage between `start`, `None` for a client that opened since, and `end`,
    /// `wall_us` apart.
    fn new(
        owner: ClientOwner,
        (start, end): (Option<&DrmClient>, &DrmClient),
        wall_us: u64,
        frames: Frames,
    ) -> Self {
        let engines: BTreeMap<String, u64> = end
            .engines
            .iter()
            .filter_map(|(name, usage)| {
                let started = start.and_then(|start| start.engines.get(name));
                busy_us_between(started, *usage, wall_us).map(|busy| (name.clone(), busy))
            })
            .collect();
        let drawing_busy_us = DRAWING_ENGINES
            .iter()
            .find_map(|name| engines.get(*name).copied());
        #[expect(
            clippy::cast_precision_loss,
            reason = "microseconds and counts fit in f64"
        )]
        let per_frame = |frames: usize| {
            drawing_busy_us
                .filter(|_| frames > 0)
                .map(|busy| busy as f64 / frames as f64)
        };
        Self {
            owner,
            driver: end.driver.clone(),
            pdev: end.pdev.clone(),
            client_id: end.id.get(),
            engines,
            busy_percent: drawing_busy_us.map(|busy| percent(busy, wall_us)),
            busy_us_per_window_frame: per_frame(frames.window),
            busy_us_per_terminal_frame: per_frame(frames.terminal),
            drawing_busy_us,
        }
    }
}

/// An engine's busy time between `start`, zero when absent, and `end`, `wall_us` apart, in
/// microseconds: cycles count in the share of the wall time they took; `None` for usages of two
/// kinds or cycles over no time.
fn busy_us_between(start: Option<&EngineUsage>, end: EngineUsage, wall_us: u64) -> Option<u64> {
    match (start.copied(), end) {
        (None, EngineUsage::BusyNanoseconds(end)) => Some(end / 1_000),
        (Some(EngineUsage::BusyNanoseconds(start)), EngineUsage::BusyNanoseconds(end)) => {
            Some(end.saturating_sub(start) / 1_000)
        }
        (None, EngineUsage::Cycles { busy, total }) => share_of(busy, total, wall_us),
        (
            Some(EngineUsage::Cycles {
                busy: busy_start,
                total: total_start,
            }),
            EngineUsage::Cycles { busy, total },
        ) => share_of(
            busy.saturating_sub(busy_start),
            total.saturating_sub(total_start),
            wall_us,
        ),
        (Some(_), _) => None,
    }
}

/// `wall_us` scaled by `busy` over `total`.
fn share_of(busy: u64, total: u64, wall_us: u64) -> Option<u64> {
    (total > 0).then(|| {
        let share = u128::from(busy.min(total)) * u128::from(wall_us) / u128::from(total);
        u64::try_from(share).unwrap_or(u64::MAX)
    })
}

#[expect(clippy::cast_precision_loss, reason = "microseconds fit in f64")]
fn percent(busy_us: u64, wall_us: u64) -> f64 {
    busy_us as f64 * 100.0 / wall_us.max(1) as f64
}

/// The file that gives the actual clock of the GPU at PCI address `pdev`, in MHz.
fn frequency_file(pdev: &str) -> Option<PathBuf> {
    std::fs::read_dir("/sys/class/drm")
        .ok()?
        .flatten()
        .filter(|entry| {
            entry
                .file_name()
                .to_str()
                .and_then(|name| name.strip_prefix("card"))
                .is_some_and(|number| {
                    !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
                })
        })
        .find(|entry| {
            std::fs::canonicalize(entry.path().join("device"))
                .is_ok_and(|device| device.file_name().is_some_and(|name| name == pdev))
        })
        .and_then(|card| {
            FREQUENCY_FILES
                .iter()
                .map(|file| card.path().join(file))
                .find(|path| read_megahertz(path).is_some())
        })
}

fn read_megahertz(path: &Path) -> Option<u32> {
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}

/// The clock `file` gives every [`FREQUENCY_SAMPLE_INTERVAL`] until `stopped` hears or hangs up.
fn sample_clock(file: &Path, stopped: &mpsc::Receiver<()>) -> Vec<u32> {
    let mut samples = Vec::new();
    while samples.len() < FREQUENCY_SAMPLES_MAX
        && matches!(
            stopped.recv_timeout(FREQUENCY_SAMPLE_INTERVAL),
            Err(mpsc::RecvTimeoutError::Timeout)
        )
    {
        samples.extend(read_megahertz(file));
    }
    samples
}

/// Samples a GPU's clock every [`FREQUENCY_SAMPLE_INTERVAL`] on a thread of its own.
struct FrequencySampler {
    path: PathBuf,
    stop: mpsc::Sender<()>,
    thread: std::io::Result<JoinHandle<Vec<u32>>>,
}

impl FrequencySampler {
    fn start(path: PathBuf) -> Self {
        let (stop, stopped) = mpsc::channel::<()>();
        let file = path.clone();
        let thread = std::thread::Builder::new()
            .name("frame-budget-gpu-clock".to_owned())
            .spawn(move || sample_clock(&file, &stopped));
        Self { path, stop, thread }
    }

    /// Stops sampling; `None` when no sample came.
    fn stop(self) -> Option<FrequencyReport> {
        // A sampler that already stopped has dropped its receiver.
        let _ = self.stop.send(());
        let samples = self.thread.ok()?.join().ok()?;
        FrequencyReport::new(&self.path, &samples)
    }
}

/// The GPU's actual clock over the recording.
#[derive(Debug, PartialEq, Serialize)]
pub(super) struct FrequencyReport {
    pub(super) source: String,
    pub(super) samples: usize,
    pub(super) mean_mhz: f64,
    pub(super) min_mhz: u32,
    pub(super) max_mhz: u32,
}

impl FrequencyReport {
    fn new(path: &Path, samples: &[u32]) -> Option<Self> {
        let min_mhz = *samples.iter().min()?;
        let max_mhz = *samples.iter().max()?;
        #[expect(clippy::cast_precision_loss, reason = "sums of MHz fit in f64")]
        let mean_mhz = samples.iter().map(|&sample| u64::from(sample)).sum::<u64>() as f64
            / samples.len() as f64;
        Some(Self {
            source: path.display().to_string(),
            samples: samples.len(),
            mean_mhz,
            min_mhz,
            max_mhz,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn busy_time_is_the_difference_in_nanoseconds_or_the_cycles_share_of_the_wall_time() {
        let busy = EngineUsage::BusyNanoseconds;
        assert_eq!(
            busy_us_between(Some(&busy(1_000_000)), busy(4_000_000), 1),
            Some(3_000)
        );
        assert_eq!(busy_us_between(None, busy(2_000), 1), Some(2));
        let cycles = |busy, total| EngineUsage::Cycles { busy, total };
        assert_eq!(
            busy_us_between(Some(&cycles(100, 1_000)), cycles(350, 2_000), 10_000),
            Some(2_500)
        );
        assert_eq!(
            busy_us_between(Some(&cycles(5, 9)), cycles(5, 9), 10_000),
            None
        );
        assert_eq!(busy_us_between(Some(&busy(1)), cycles(5, 9), 10_000), None);
    }
}
