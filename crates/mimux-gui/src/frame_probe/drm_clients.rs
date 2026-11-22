//! The DRM clients of a process and how long each engine of their GPU worked for them, from the
//! kernel's DRM usage statistics in `/proc/<pid>/fdinfo` (its `drm-usage-stats` documentation),
//! for [the frame budget scene](crate::dev_agents::run_frame_budget). A DRM client is one open DRM
//! file; descriptors duplicated from it show the same client id.
//!
//! The render thread's context may open clients of its own. A probe arms
//! [`arm_render_thread_claim`] before the window opens, and the render thread's context then
//! claims the clients that appear across its EGL display's initialization through a
//! [`DisplayScan`]; without the probe the context scans nothing.

use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
};

use rustix::process::Pid;

/// Descriptors a scan reads at most in one process.
const DESCRIPTORS_MAX: usize = 4096;
const BUSY_UNIT: &str = "ns";

/// A DRM client's id, which the kernel numbers across its DRM devices.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub(crate) struct DrmClientId(u64);

impl DrmClientId {
    pub(crate) const fn get(self) -> u64 {
        self.0
    }
}

/// What tells DRM clients apart: the id and the device's PCI address.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub(crate) struct DrmClientKey {
    pub(crate) pdev: Option<String>,
    pub(crate) id: DrmClientId,
}

/// How much an engine worked for a client since the client opened.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum EngineUsage {
    /// Busy time, as `drm-engine-<name>` gives it, as i915 and amdgpu do.
    BusyNanoseconds(u64),
    /// The engine's cycles on the client's work and the cycles that passed meanwhile, as xe's
    /// `drm-cycles-<class>` and `drm-total-cycles-<class>` give them.
    Cycles { busy: u64, total: u64 },
}

/// One DRM client's usage statistics.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct DrmClient {
    pub(crate) driver: String,
    pub(crate) pdev: Option<String>,
    pub(crate) id: DrmClientId,
    /// Each engine's usage by its name, such as `render` or `rcs`.
    pub(crate) engines: BTreeMap<String, EngineUsage>,
}

impl DrmClient {
    pub(crate) fn key(&self) -> DrmClientKey {
        DrmClientKey {
            pdev: self.pdev.clone(),
            id: self.id,
        }
    }

    /// Reads one descriptor's fdinfo; `None` unless it names a DRM driver and a client id.
    pub(crate) fn parse(fdinfo: &str) -> Option<Self> {
        let mut driver = None;
        let mut pdev = None;
        let mut id = None;
        let mut engines = BTreeMap::new();
        let mut cycles: BTreeMap<&str, u64> = BTreeMap::new();
        let mut total_cycles: BTreeMap<&str, u64> = BTreeMap::new();
        for line in fdinfo.lines().filter_map(StatLine::parse) {
            match line {
                StatLine::Driver(name) => driver = Some(name.to_owned()),
                StatLine::Pdev(address) => pdev = Some(address.to_owned()),
                StatLine::ClientId(client) => id = Some(DrmClientId(client)),
                StatLine::EngineBusy(name, nanoseconds) => {
                    engines.insert(name.to_owned(), EngineUsage::BusyNanoseconds(nanoseconds));
                }
                StatLine::Cycles(class, count) => {
                    cycles.insert(class, count);
                }
                StatLine::TotalCycles(class, count) => {
                    total_cycles.insert(class, count);
                }
            }
        }
        for (class, busy) in cycles {
            if let Some(&total) = total_cycles.get(class) {
                engines.insert(class.to_owned(), EngineUsage::Cycles { busy, total });
            }
        }
        Some(Self {
            driver: driver?,
            pdev,
            id: id?,
            engines,
        })
    }
}

/// One fdinfo line the usage statistics name.
enum StatLine<'a> {
    Driver(&'a str),
    Pdev(&'a str),
    ClientId(u64),
    EngineBusy(&'a str, u64),
    Cycles(&'a str, u64),
    TotalCycles(&'a str, u64),
}

impl<'a> StatLine<'a> {
    /// `line`'s statistic; `None` for another line, an engine's capacity, or a value that does
    /// not read.
    fn parse(line: &'a str) -> Option<Self> {
        let (key, value) = line.split_once(':')?;
        let value = value.trim();
        let key = key.trim();
        Some(match key {
            "drm-driver" => Self::Driver(value),
            "drm-pdev" => Self::Pdev(value),
            "drm-client-id" => Self::ClientId(value.parse().ok()?),
            _ => {
                if let Some(class) = key.strip_prefix("drm-total-cycles-") {
                    Self::TotalCycles(class, value.parse().ok()?)
                } else if let Some(class) = key.strip_prefix("drm-cycles-") {
                    Self::Cycles(class, value.parse().ok()?)
                } else {
                    let name = key
                        .strip_prefix("drm-engine-")
                        .filter(|name| !name.starts_with("capacity-"))?;
                    Self::EngineBusy(name, busy_nanoseconds(value)?)
                }
            }
        })
    }
}

/// The nanoseconds of a `N ns` value.
fn busy_nanoseconds(value: &str) -> Option<u64> {
    let mut words = value.split_whitespace();
    let nanoseconds = words.next()?.parse().ok()?;
    (words.next() == Some(BUSY_UNIT) && words.next().is_none()).then_some(nanoseconds)
}

/// A process's `/proc` directory.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ProcessDirectory(PathBuf);

impl ProcessDirectory {
    /// This process's.
    pub(crate) fn own() -> Self {
        Self(PathBuf::from("/proc/self"))
    }

    pub(crate) fn from_pid(pid: Pid) -> Self {
        Self(PathBuf::from(format!("/proc/{}", pid.as_raw_nonzero())))
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }

    /// The DRM clients behind the process's descriptors, each once; descriptors that close or
    /// that name no DRM client meanwhile count for none.
    pub(crate) fn drm_clients(&self) -> io::Result<BTreeMap<DrmClientKey, DrmClient>> {
        let mut clients = BTreeMap::new();
        for entry in std::fs::read_dir(self.0.join("fdinfo"))?.take(DESCRIPTORS_MAX) {
            let Ok(entry) = entry else {
                continue;
            };
            let Ok(fdinfo) = std::fs::read_to_string(entry.path()) else {
                continue;
            };
            if let Some(client) = DrmClient::parse(&fdinfo) {
                clients.entry(client.key()).or_insert(client);
            }
        }
        Ok(clients)
    }
}

/// Whether the render thread's context claims the DRM clients it opens, and which it claimed.
enum RenderThreadClaim {
    Off,
    Armed,
    Claimed(BTreeSet<DrmClientKey>),
}

static RENDER_THREAD_CLAIM: Mutex<RenderThreadClaim> = Mutex::new(RenderThreadClaim::Off);

fn render_thread_claim() -> std::sync::MutexGuard<'static, RenderThreadClaim> {
    RENDER_THREAD_CLAIM
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
}

/// Has render threads that start from now on claim the DRM clients their contexts open.
pub(crate) fn arm_render_thread_claim() {
    let mut claim = render_thread_claim();
    if matches!(*claim, RenderThreadClaim::Off) {
        *claim = RenderThreadClaim::Armed;
    }
}

/// The DRM clients render threads claimed; `None` until one claimed after
/// [`arm_render_thread_claim`], and empty when their contexts opened no client of their own.
pub(crate) fn render_thread_clients() -> Option<BTreeSet<DrmClientKey>> {
    match &*render_thread_claim() {
        RenderThreadClaim::Claimed(clients) => Some(clients.clone()),
        RenderThreadClaim::Off | RenderThreadClaim::Armed => None,
    }
}

/// This process's DRM clients before a render thread's context initialized its EGL display.
pub(crate) struct DisplayScan(BTreeSet<DrmClientKey>);

impl DisplayScan {
    /// Scans this process's DRM clients, once a probe armed the claim.
    pub(crate) fn before_display() -> Option<Self> {
        if matches!(*render_thread_claim(), RenderThreadClaim::Off) {
            return None;
        }
        Some(Self(own_client_keys()))
    }

    /// Claims the DRM clients that appeared since the scan for the render thread.
    pub(crate) fn after_display(self) {
        let appeared: BTreeSet<DrmClientKey> = own_client_keys()
            .into_iter()
            .filter(|key| !self.0.contains(key))
            .collect();
        let mut claim = render_thread_claim();
        match &mut *claim {
            RenderThreadClaim::Claimed(clients) => clients.extend(appeared),
            RenderThreadClaim::Off | RenderThreadClaim::Armed => {
                *claim = RenderThreadClaim::Claimed(appeared);
            }
        }
    }
}

fn own_client_keys() -> BTreeSet<DrmClientKey> {
    ProcessDirectory::own()
        .drm_clients()
        .map_or_default(|clients| clients.into_keys().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_busy_time_reads_in_nanoseconds_without_the_capacities() {
        let fdinfo = "pos:\t0\nflags:\t02100002\nmnt_id:\t26\nino:\t1077\n\
                      drm-driver:\ti915\ndrm-client-id:\t41\ndrm-pdev:\t0000:00:02.0\n\
                      drm-total-system0:\t5 MiB\ndrm-engine-render:\t9288864723 ns\n\
                      drm-engine-copy:\t0 ns\ndrm-engine-capacity-video:\t2\n\
                      drm-engine-video:\t12 ns\n";
        let client = DrmClient::parse(fdinfo).unwrap();
        assert_eq!(client.driver, "i915");
        assert_eq!(client.pdev.as_deref(), Some("0000:00:02.0"));
        assert_eq!(client.id.get(), 41);
        assert_eq!(
            client.engines,
            BTreeMap::from([
                ("copy".to_owned(), EngineUsage::BusyNanoseconds(0)),
                (
                    "render".to_owned(),
                    EngineUsage::BusyNanoseconds(9_288_864_723)
                ),
                ("video".to_owned(), EngineUsage::BusyNanoseconds(12)),
            ])
        );
    }

    #[test]
    fn xe_cycles_pair_each_class_with_its_total() {
        let fdinfo = "drm-driver:\txe\ndrm-client-id:\t7\ndrm-pdev:\t0000:00:02.0\n\
                      drm-cycles-rcs:\t28257900\ndrm-total-cycles-rcs:\t7655183225\n\
                      drm-cycles-bcs:\t0\ndrm-total-cycles-bcs:\t7655183225\n\
                      drm-cycles-vcs:\t15\n";
        let client = DrmClient::parse(fdinfo).unwrap();
        assert_eq!(
            client.engines,
            BTreeMap::from([
                (
                    "bcs".to_owned(),
                    EngineUsage::Cycles {
                        busy: 0,
                        total: 7_655_183_225
                    }
                ),
                (
                    "rcs".to_owned(),
                    EngineUsage::Cycles {
                        busy: 28_257_900,
                        total: 7_655_183_225
                    }
                ),
            ])
        );
    }

    #[test]
    fn a_descriptor_without_a_driver_or_a_client_id_names_no_client() {
        assert_eq!(DrmClient::parse("pos:\t0\nflags:\t02\n"), None);
        assert_eq!(DrmClient::parse("drm-driver:\tnvidia-drm\n"), None);
        let client = DrmClient::parse("drm-driver:\tnvidia-drm\ndrm-client-id:\t3\n").unwrap();
        assert_eq!((client.pdev, client.engines), (None, BTreeMap::new()));
    }
}
