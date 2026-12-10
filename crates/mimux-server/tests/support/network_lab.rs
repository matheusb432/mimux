#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

//! Boxes a test can put to sleep, each in a network namespace of its own.
//!
//! [`NetworkLab::enter`] reruns the calling test inside new user, network, mount, and PID
//! namespaces, so no step needs root. The test's own namespace is the hub: a veth pair links each
//! box to it, and it forwards between the boxes, so the test, and any server it starts in the hub,
//! reach each box at its address and by its name. Pausing a box makes both ends of its link drop
//! every packet, as a suspended machine's network does: connecting to it times out, established
//! connections stop delivering without closing, and datagrams vanish, while the box's processes
//! keep running. Neighbour entries are permanent, so no address lookup fails while a box sleeps,
//! as none does for a Tailscale peer.
//!
//! The hub has no default route, so a server the test starts there reports the hub's ends of the
//! links as its LAN addresses, each once the kernel marks its link running, which can take a second
//! after [`NetworkLab::add_box`] returns.
//!
//! [`LabBox::add_second_card`] links a box to the hub twice on one subnet, as a laptop on both
//! cable and Wi-Fi.
//!
//! Each box runs OpenSSH's `sshd` on port 22, and [`NetworkLab::ssh_directory`] holds an `ssh`
//! that reaches the boxes with the lab's key and no user configuration, so a server configured with
//! a box as a host reaches it over real `ssh`. Inside the lab, `/etc/passwd`, `/etc/group`,
//! `/etc/hosts` and `/etc/nsswitch.conf` are the lab's own: the user's home is the lab's, its shell
//! is `/bin/sh`, and names resolve only to the boxes.
//!
//! A server that a box runs binds its stream port only at loopback and at its enabled access
//! routes' addresses, and a box's link address is neither, so a server that a test reaches over the
//! link takes [`BOX_SERVER_WEBTRANSPORT_ARGS`].
//!
//! The lab needs unprivileged user namespaces, util-linux's `unshare`, iproute2's `ip` and `tc`
//! with the kernel's `veth` and `sch_netem` modules, and OpenSSH's `ssh`, `sshd` and `ssh-keygen`.

use std::{
    ffi::OsStr,
    fmt::Write as _,
    fs::File,
    io::Write as _,
    net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Mutex, mpsc},
    thread,
    time::{Duration, Instant, SystemTime},
};

use anyhow::Context as _;
use nix::sched::CloneFlags;

use super::tailscale_installation::TailscaleInstallation;

/// Names the file a rerun test creates once it runs inside the lab, which also tells the rerun
/// that it is inside.
/// Has a box's server take WebTransport at every address of the box's namespace, its link's
/// address included.
pub const BOX_SERVER_WEBTRANSPORT_ARGS: [&str; 2] = ["--webtransport-interface", "::"];

const LAB_MARKER_VARIABLE: &str = "MIMUX_NETWORK_LAB_MARKER";
/// Bounds a test's rerun inside the lab, below the slow timeout that ends a test.
const LAB_RUN_DURATION_MAX: Duration = Duration::from_secs(150);
/// Bounds a box's `sshd` start.
const SSHD_START_DURATION_MAX: Duration = Duration::from_secs(5);
const BOX_COUNT_MAX: u8 = 250;
const SSH_PORT: u16 = 22;
const LAB_USER_NAME: &str = "lab-user";

/// The tools the lab runs, found before it starts so a missing one is named at once.
struct LabTools {
    ip: PathBuf,
    tc: PathBuf,
    ssh: PathBuf,
    sshd: PathBuf,
    ssh_keygen: PathBuf,
}

impl LabTools {
    fn find() -> anyhow::Result<Self> {
        Ok(Self {
            ip: find_tool("ip")?,
            tc: find_tool("tc")?,
            ssh: find_tool("ssh")?,
            sshd: find_tool("sshd")?,
            ssh_keygen: find_tool("ssh-keygen")?,
        })
    }
}

/// Finds `name` on `PATH` or in the system directories some distributions keep off a user's path.
fn find_tool(name: &str) -> anyhow::Result<PathBuf> {
    let inherited = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&inherited)
        .chain(["/usr/sbin", "/sbin"].map(PathBuf::from))
        .map(|directory| directory.join(name))
        .find(|candidate| candidate.is_file())
        .with_context(|| format!("the network lab needs {name} on PATH or in /usr/sbin"))
}

/// A network namespace, kept alive by this handle.
struct Namespace(File);

impl Namespace {
    /// The namespace of the process's first thread, which the lab never moves.
    fn hub() -> anyhow::Result<Self> {
        File::open("/proc/self/ns/net")
            .map(Self)
            .context("opening the hub's network namespace")
    }

    fn create() -> anyhow::Result<Self> {
        thread::spawn(|| {
            nix::sched::unshare(CloneFlags::CLONE_NEWNET)
                .context("creating a network namespace")?;
            File::open("/proc/thread-self/ns/net")
                .map(Self)
                .context("opening a new network namespace")
        })
        .join()
        .unwrap()
    }

    /// Runs `work` on a thread inside this namespace, where every socket it creates and every
    /// process it starts belongs to the namespace.
    fn run<T: Send>(&self, work: impl FnOnce() -> T + Send) -> T {
        thread::scope(|scope| {
            let worker = scope.spawn(|| {
                nix::sched::setns(&self.0, CloneFlags::CLONE_NEWNET).unwrap();
                work()
            });
            worker
                .join()
                .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
        })
    }

    fn command(&self, program: &Path, args: &[&str], input: Option<&str>) -> anyhow::Result<()> {
        let description = format!("{} {}", program.display(), args.join(" "));
        let output = self.run(|| -> anyhow::Result<_> {
            let mut child = Command::new(program)
                .args(args)
                .stdin(if input.is_some() {
                    Stdio::piped()
                } else {
                    Stdio::null()
                })
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()?;
            if let Some(input) = input {
                child.stdin.take().unwrap().write_all(input.as_bytes())?;
            }
            Ok(child.wait_with_output()?)
        });
        let output = output.with_context(|| format!("running {description}"))?;
        anyhow::ensure!(
            output.status.success(),
            "{description} failed ({}): {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        );
        Ok(())
    }
}

/// Boxes on links the test can pause, reached from the test's own network namespace.
pub struct NetworkLab {
    directory: tempfile::TempDir,
    tools: LabTools,
    hub: Namespace,
    hosts: Vec<(String, Ipv4Addr)>,
}

impl NetworkLab {
    /// Reruns the test named `test_path`, its path in the integration target, inside the lab and
    /// returns [`None`] once that run passes, failing when it fails; inside, returns the lab.
    ///
    /// A test that calls this ends when it returns [`None`] and does its work inside the lab.
    pub fn enter(test_path: &str) -> Option<Self> {
        if let Some(marker) = std::env::var_os(LAB_MARKER_VARIABLE) {
            std::fs::write(marker, "").unwrap();
            Some(Self::start().unwrap())
        } else {
            rerun_inside_lab(test_path);
            None
        }
    }

    fn start() -> anyhow::Result<Self> {
        let tools = LabTools::find()?;
        let directory = tempfile::tempdir()?;
        let hub = Namespace::hub()?;
        hub.command(&tools.ip, &["link", "set", "lo", "up"], None)?;
        std::fs::write("/proc/sys/net/ipv4/ip_forward", "1")
            .context("letting the hub forward between boxes")?;
        let lab = Self {
            directory,
            tools,
            hub,
            hosts: Vec::new(),
        };
        lab.isolate_system_files()?;
        lab.write_ssh_client()?;
        Ok(lab)
    }

    /// Replaces the system files `ssh`, `sshd`, and name lookups read with the lab's own.
    fn isolate_system_files(&self) -> anyhow::Result<()> {
        let home = self.path("home");
        std::fs::create_dir(&home)?;
        let user = nix::unistd::getuid();
        let group = nix::unistd::getgid();
        let files = [
            (
                "passwd",
                format!(
                    "{LAB_USER_NAME}:x:{user}:{group}::{}:/bin/sh\n",
                    home.display()
                ),
            ),
            ("group", format!("{LAB_USER_NAME}:x:{group}:\n")),
            (
                "nsswitch.conf",
                "passwd: files\ngroup: files\nshadow: files\nhosts: files\n".to_owned(),
            ),
            ("hosts", String::new()),
        ];
        for (name, content) in files {
            let source = self.path(name);
            std::fs::write(&source, content)?;
            let target = Path::new("/etc").join(name);
            nix::mount::mount(
                Some(&source),
                &target,
                None::<&str>,
                nix::mount::MsFlags::MS_BIND,
                None::<&str>,
            )
            .with_context(|| format!("putting the lab's {} in place", target.display()))?;
        }
        self.write_hosts()
    }

    /// Rewrites the lab's hosts file in place, which keeps the file its bind mount shows.
    fn write_hosts(&self) -> anyhow::Result<()> {
        let mut hosts = "127.0.0.1 localhost\n".to_owned();
        for (name, address) in &self.hosts {
            writeln!(hosts, "{address} {name}")?;
        }
        std::fs::write(self.path("hosts"), hosts).context("writing the lab's hosts")
    }

    fn write_ssh_client(&self) -> anyhow::Result<()> {
        for key in ["host_key", "client_key"] {
            let path = self.path(key);
            let status = Command::new(&self.tools.ssh_keygen)
                .args(["-q", "-t", "ed25519", "-N", "", "-f"])
                .arg(&path)
                .stdin(Stdio::null())
                .status()?;
            anyhow::ensure!(status.success(), "ssh-keygen failed ({status})");
        }
        std::fs::copy(self.path("client_key.pub"), self.path("authorized_keys"))?;
        std::fs::write(
            self.path("ssh_config"),
            format!(
                "Host *\n  IdentityFile {}\n  IdentitiesOnly yes\n  UserKnownHostsFile /dev/null\n  \
                 GlobalKnownHostsFile /dev/null\n  StrictHostKeyChecking no\n  LogLevel ERROR\n",
                self.path("client_key").display()
            ),
        )?;
        let directory = self.ssh_directory();
        std::fs::create_dir(&directory)?;
        write_executable(
            &directory.join("ssh"),
            &format!(
                "#!/bin/sh\nexec '{}' -F '{}' \"$@\"\n",
                self.tools.ssh.display(),
                self.path("ssh_config").display()
            ),
        )
    }

    fn path(&self, name: impl AsRef<Path>) -> PathBuf {
        self.directory.path().join(name)
    }

    /// The directory of an `ssh` that reaches every box by name with the lab's key, to search
    /// first on the `PATH` of a server that has boxes as configured hosts.
    pub fn ssh_directory(&self) -> PathBuf {
        self.path("ssh-client")
    }

    /// Adds a box that answers as `name`, linked to the hub, with its `sshd` listening.
    pub fn add_box(&mut self, name: &str) -> LabBox {
        self.try_add_box(name)
            .with_context(|| format!("adding {name} to the network lab"))
            .unwrap()
    }

    fn try_add_box(&mut self, name: &str) -> anyhow::Result<LabBox> {
        let index = u8::try_from(self.hosts.len() + 1)
            .ok()
            .filter(|index| *index <= BOX_COUNT_MAX)
            .context("the network lab holds at most 250 boxes")?;
        let link = BoxLink::new(index);
        let namespace = Namespace::create()?;
        namespace.command(
            &self.tools.ip,
            &[
                "link",
                "add",
                &link.box_device,
                "address",
                &link.box_hardware_address,
                "type",
                "veth",
                "peer",
                "name",
                &link.hub_device,
                "address",
                &link.hub_hardware_address,
                "netns",
                &std::process::id().to_string(),
            ],
            None,
        )?;
        namespace.command(
            &self.tools.ip,
            &["-batch", "-"],
            Some(&format!(
                "link set lo up\n\
                 addr add {box_address}/24 dev {device}\n\
                 link set {device} up\n\
                 neigh replace {hub_address} lladdr {hub_hardware} dev {device} nud permanent\n\
                 route add default via {hub_address}\n",
                box_address = link.box_address,
                hub_address = link.hub_address,
                hub_hardware = link.hub_hardware_address,
                device = link.box_device,
            )),
        )?;
        self.hub.command(
            &self.tools.ip,
            &["-batch", "-"],
            Some(&format!(
                "addr add {hub_address}/24 dev {device}\n\
                 link set {device} up\n\
                 neigh replace {box_address} lladdr {box_hardware} dev {device} nud permanent\n",
                box_address = link.box_address,
                hub_address = link.hub_address,
                box_hardware = link.box_hardware_address,
                device = link.hub_device,
            )),
        )?;
        self.hosts.push((name.to_owned(), link.box_address));
        self.write_hosts()?;

        let directory = self.path(Path::new("boxes").join(name));
        let login_directory = directory.join("login");
        std::fs::create_dir_all(&login_directory)?;
        let sshd = self.start_sshd(&namespace, &directory, &login_directory, link.box_address)?;
        Ok(LabBox {
            name: name.to_owned(),
            link,
            namespace,
            hub: Namespace::hub()?,
            ip: self.tools.ip.clone(),
            tc: self.tools.tc.clone(),
            login_directory,
            sshd,
            pause: Mutex::new(None),
        })
    }

    fn start_sshd(
        &self,
        namespace: &Namespace,
        directory: &Path,
        login_directory: &Path,
        address: Ipv4Addr,
    ) -> anyhow::Result<Child> {
        let inherited = std::env::var_os("PATH").unwrap_or_default();
        let path = std::env::join_paths(
            std::iter::once(login_directory.to_path_buf()).chain(std::env::split_paths(&inherited)),
        )?;
        let configuration = directory.join("sshd_config");
        std::fs::write(
            &configuration,
            format!(
                "ListenAddress {address}:{SSH_PORT}\nHostKey {}\nAuthorizedKeysFile {}\n\
                 PidFile none\nUsePAM no\nStrictModes no\nPasswordAuthentication no\n\
                 KbdInteractiveAuthentication no\nSetEnv \"PATH={}\"\nLogLevel ERROR\n",
                self.path("host_key").display(),
                self.path("authorized_keys").display(),
                Path::new(&path).display(),
            ),
        )?;
        let log = File::create(directory.join("sshd.log"))?;
        let mut sshd = namespace.run(|| {
            Command::new(&self.tools.sshd)
                .args([OsStr::new("-D"), OsStr::new("-e"), OsStr::new("-f")])
                .arg(&configuration)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(log)
                .spawn()
        })?;
        let deadline = Instant::now() + SSHD_START_DURATION_MAX;
        let listening = SocketAddr::from((address, SSH_PORT));
        while TcpStream::connect_timeout(&listening, Duration::from_millis(200)).is_err() {
            let exited = sshd.try_wait()?;
            if exited.is_some() || Instant::now() >= deadline {
                let _ = sshd.kill();
                let _ = sshd.wait();
                anyhow::bail!(
                    "sshd did not listen at {listening} ({exited:?}): {}",
                    std::fs::read_to_string(directory.join("sshd.log")).unwrap_or_default()
                );
            }
            thread::sleep(Duration::from_millis(20));
        }
        Ok(sshd)
    }
}

/// Reruns `test_path` in this test binary inside new namespaces, which end with it, and waits a
/// bounded time for it to pass.
fn rerun_inside_lab(test_path: &str) {
    let marker_directory = tempfile::tempdir().unwrap();
    let marker = marker_directory.path().join("entered");
    let mut rerun = Command::new(find_tool("unshare").unwrap())
        .args([
            "--user",
            "--map-current-user",
            "--keep-caps",
            "--net",
            "--mount",
            "--pid",
            "--fork",
            "--kill-child",
            "--mount-proc",
            "--",
        ])
        .arg(std::env::current_exe().unwrap())
        .args([test_path, "--exact", "--nocapture", "--test-threads", "1"])
        .env(LAB_MARKER_VARIABLE, &marker)
        .stdin(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + LAB_RUN_DURATION_MAX;
    let status = loop {
        if let Some(status) = rerun.try_wait().unwrap() {
            break Some(status);
        }
        if Instant::now() >= deadline {
            let _ = rerun.kill();
            let _ = rerun.wait();
            break None;
        }
        thread::sleep(Duration::from_millis(50));
    };
    assert!(
        status.is_some(),
        "{test_path} outlasted {LAB_RUN_DURATION_MAX:?} inside the network lab"
    );
    let status = status.unwrap();
    assert!(
        marker.exists(),
        "{test_path} did not run inside the network lab ({status}); unshare's output above says \
         why, or no test has that path"
    );
    assert!(
        status.success(),
        "{test_path} failed inside the network lab ({status})"
    );
}

fn write_executable(path: &Path, content: &str) -> anyhow::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;

    std::fs::write(path, content)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))?;
    Ok(())
}

/// The veth pair between the hub and box number `index`, on a subnet of its own.
struct BoxLink {
    hub_device: String,
    box_device: String,
    hub_address: Ipv4Addr,
    box_address: Ipv4Addr,
    hub_hardware_address: String,
    box_hardware_address: String,
}

impl BoxLink {
    fn new(index: u8) -> Self {
        Self {
            hub_device: format!("hub{index}"),
            box_device: format!("box{index}"),
            hub_address: Ipv4Addr::new(10, 77, index, 1),
            box_address: Ipv4Addr::new(10, 77, index, 2),
            hub_hardware_address: format!("02:00:00:77:{index:02x}:01"),
            box_hardware_address: format!("02:00:00:77:{index:02x}:02"),
        }
    }
}

/// A box's second card, linked to the hub beside its first.
pub struct SecondCard {
    hub_device: String,
    box_device: String,
}

impl SecondCard {
    /// The name of the hub's end of this card's link.
    pub fn hub_device_name(&self) -> &str {
        &self.hub_device
    }
}

/// When a box's link went silent.
#[derive(Clone, Copy, Debug)]
pub struct Pause {
    started: Instant,
    started_at: SystemTime,
}

impl Pause {
    /// How long the box has been silent.
    pub fn elapsed(&self) -> Duration {
        self.started.elapsed()
    }

    /// The wall-clock time the box went silent, to compare with times a server reports.
    pub fn started_at(&self) -> SystemTime {
        self.started_at
    }
}

/// A box in the lab, whose link to the hub the test pauses and resumes.
pub struct LabBox {
    name: String,
    link: BoxLink,
    namespace: Namespace,
    hub: Namespace,
    ip: PathBuf,
    tc: PathBuf,
    login_directory: PathBuf,
    sshd: Child,
    pause: Mutex<Option<Pause>>,
}

impl LabBox {
    pub fn address(&self) -> Ipv4Addr {
        self.link.box_address
    }

    /// Where this box reaches the hub, such as a service the test runs there for the box.
    pub fn hub_address(&self) -> Ipv4Addr {
        self.link.hub_address
    }

    /// The card address of the hub's end of this box's link, which this box finds as its default
    /// gateway's.
    pub fn hub_hardware_address(&self) -> &str {
        &self.link.hub_hardware_address
    }

    /// The name of this box's end of its link, its interface toward the hub.
    pub fn device_name(&self) -> &str {
        &self.link.box_device
    }

    /// Links a second card of this box to the hub, on the subnet of its first and with the same
    /// default gateway at a higher metric, as Wi-Fi beside a cable on one home network, and has the
    /// kernel prefer it for the subnet's broadcast address, as it prefers the card that joined the
    /// network first. [`Self::pause`] leaves the second card's link alone.
    pub fn add_second_card(&self) -> SecondCard {
        self.try_add_second_card()
            .with_context(|| format!("adding a second card to {}", self.name))
            .unwrap()
    }

    fn try_add_second_card(&self) -> anyhow::Result<SecondCard> {
        let card = SecondCard {
            hub_device: format!("{}second", self.link.hub_device),
            box_device: format!("{}second", self.link.box_device),
        };
        self.namespace.command(
            &self.ip,
            &[
                "link",
                "add",
                &card.box_device,
                "type",
                "veth",
                "peer",
                "name",
                &card.hub_device,
                "netns",
                &std::process::id().to_string(),
            ],
            None,
        )?;
        self.hub
            .command(&self.ip, &["link", "set", &card.hub_device, "up"], None)?;
        let [first, second, third, _] = self.link.box_address.octets();
        self.namespace.command(
            &self.ip,
            &["-batch", "-"],
            Some(&format!(
                "addr add {second_address}/24 dev {second_device}\n\
                 link set {second_device} up\n\
                 neigh replace {hub_address} lladdr {hub_hardware} dev {second_device} nud permanent\n\
                 route add default via {hub_address} dev {second_device} metric 600\n\
                 route del table local broadcast {broadcast} dev {first_device}\n\
                 route append table local broadcast {broadcast} dev {first_device} proto kernel \
                 scope link src {first_address}\n",
                second_address = Ipv4Addr::new(first, second, third, 3),
                second_device = card.box_device,
                hub_address = self.link.hub_address,
                hub_hardware = self.link.hub_hardware_address,
                broadcast = self.broadcast_address(),
                first_device = self.link.box_device,
                first_address = self.link.box_address,
            )),
        )?;
        Ok(card)
    }

    /// The broadcast address of this box's subnet.
    pub fn broadcast_address(&self) -> Ipv4Addr {
        let [first, second, third, _] = self.link.box_address.octets();
        Ipv4Addr::new(first, second, third, 255)
    }

    /// The card address of this box's end of its link.
    pub fn hardware_address(&self) -> &str {
        &self.link.box_hardware_address
    }

    /// The name of the hub's end of this box's link.
    pub fn hub_device_name(&self) -> &str {
        &self.link.hub_device
    }

    /// Where other boxes and the test reach `port` on this box.
    pub fn socket_address(&self, port: u16) -> SocketAddr {
        SocketAddr::V4(SocketAddrV4::new(self.address(), port))
    }

    /// The directory searched first by commands other boxes run here over `ssh`, where a test
    /// puts the `mimux` that answers them.
    pub fn login_directory(&self) -> &Path {
        &self.login_directory
    }

    /// Runs `work` on a thread inside this box's network namespace, where every socket it
    /// creates and every process it starts belongs to the box, such as a server and the check
    /// that it listens on the box's loopback.
    pub fn run<T: Send>(&self, work: impl FnOnce() -> T + Send) -> T {
        self.namespace.run(work)
    }

    /// Runs the task `start` returns on a thread inside this box's network namespace, as a
    /// service on the box, until the returned guard drops.
    pub fn serve<Task>(&self, start: impl FnOnce() -> Task + Send + 'static) -> BoxService
    where
        Task: Future<Output = ()> + 'static,
    {
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let namespace = Namespace(self.namespace.0.try_clone().unwrap());
        let worker = thread::spawn(move || {
            nix::sched::setns(&namespace.0, CloneFlags::CLONE_NEWNET).unwrap();
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(async move {
                tokio::select! {
                    _ = stopped => {}
                    () = start() => {}
                }
            });
        });
        BoxService {
            stop: Some(stop),
            worker: Some(worker),
        }
    }

    /// Accepts connections at this box's address on `port` and forwards each to the box's
    /// loopback on the same port, as Tailscale Serve fronts a server that listens only on
    /// loopback; forwarding ends when the returned guard drops. Requests it forwards name the
    /// box's address, which a server answers when it runs from [`Self::tailscale_installation`].
    pub fn forward_to_loopback(&self, port: u16) -> LoopbackForward {
        LoopbackForward::start(&self.namespace, self.socket_address(port), port)
    }

    /// An installation whose Tailscale access is on at this box's address, which stands in for
    /// the box's Tailscale name, as [`Self::forward_to_loopback`] stands in for Tailscale Serve.
    pub fn tailscale_installation(&self) -> TailscaleInstallation {
        TailscaleInstallation::enabled_at(&format!("https://{}", self.address()))
    }

    /// Makes the box's link drop every packet in both directions until [`Self::resume`].
    pub fn pause(&self) {
        let mut pause = self.pause.lock().unwrap();
        assert!(pause.is_none(), "{} is already paused", self.name);
        let started = Pause {
            started: Instant::now(),
            started_at: SystemTime::now(),
        };
        let silence = ["root", "netem", "loss", "100%"];
        self.hub
            .command(
                &self.tc,
                &[
                    &["qdisc", "replace", "dev", &self.link.hub_device][..],
                    &silence,
                ]
                .concat(),
                None,
            )
            .unwrap();
        self.namespace
            .command(
                &self.tc,
                &[
                    &["qdisc", "replace", "dev", &self.link.box_device][..],
                    &silence,
                ]
                .concat(),
                None,
            )
            .unwrap();
        *pause = Some(started);
    }

    /// Lets the box's link carry packets again.
    pub fn resume(&self) {
        let mut pause = self.pause.lock().unwrap();
        assert!(pause.is_some(), "{} is not paused", self.name);
        self.namespace
            .command(
                &self.tc,
                &["qdisc", "del", "dev", &self.link.box_device, "root"],
                None,
            )
            .unwrap();
        self.hub
            .command(
                &self.tc,
                &["qdisc", "del", "dev", &self.link.hub_device, "root"],
                None,
            )
            .unwrap();
        *pause = None;
    }

    /// When the box went silent, while it is paused.
    pub fn pause_state(&self) -> Option<Pause> {
        *self.pause.lock().unwrap()
    }
}

impl Drop for LabBox {
    fn drop(&mut self) {
        let _ = self.sshd.kill();
        let _ = self.sshd.wait();
    }
}

/// A task running inside a box until dropped.
pub struct BoxService {
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Drop for BoxService {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

/// Forwards a box's address to its loopback until dropped.
pub struct LoopbackForward {
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    worker: Option<thread::JoinHandle<()>>,
}

impl LoopbackForward {
    fn start(namespace: &Namespace, listen: SocketAddr, port: u16) -> Self {
        let (stop, stopped) = tokio::sync::oneshot::channel();
        let (bound, listening) = mpsc::sync_channel(1);
        let namespace = Namespace(namespace.0.try_clone().unwrap());
        let worker = thread::spawn(move || {
            nix::sched::setns(&namespace.0, CloneFlags::CLONE_NEWNET).unwrap();
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(forward(listen, port, stopped, bound));
        });
        listening
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .unwrap();
        Self {
            stop: Some(stop),
            worker: Some(worker),
        }
    }
}

async fn forward(
    listen: SocketAddr,
    port: u16,
    mut stopped: tokio::sync::oneshot::Receiver<()>,
    bound: mpsc::SyncSender<std::io::Result<()>>,
) {
    let listener = match tokio::net::TcpListener::bind(listen).await {
        Ok(listener) => {
            let _ = bound.send(Ok(()));
            listener
        }
        Err(error) => {
            let _ = bound.send(Err(error));
            return;
        }
    };
    let loopback = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    loop {
        tokio::select! {
            _ = &mut stopped => return,
            accepted = listener.accept() => {
                let Ok((mut inbound, _)) = accepted else { return };
                tokio::spawn(async move {
                    if let Ok(mut outbound) = tokio::net::TcpStream::connect(loopback).await {
                        let _ = tokio::io::copy_bidirectional(&mut inbound, &mut outbound).await;
                    }
                });
            }
        }
    }
}

impl Drop for LoopbackForward {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
