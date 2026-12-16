//! Checks, in headless Chromium at phone size, that the phone app leaves a box that says it is
//! going to sleep at once, and says why: two isolated servers serve one workspace, `tower`, which
//! served the page and which the app calls, and `gus`. `tower`'s logind is a stand-in on a private
//! bus, beside a stand-in GNOME idle monitor that reports an hour without input. When the stand-in
//! logind says the machine is about to sleep, `tower` sends the app a notice on its WebTransport
//! connection and closes it; the app moves to `gus` well before the checks that confirm an outage
//! could, and its status mark says `tower went to sleep at <time> (idle), using gus`, since `gus`
//! itself never heard `tower` announce it. `gus`'s networks are a stand-in file that puts it on
//! `tower`'s home network over loopback, so the details offer to wake `tower`, and their Wake
//! sends the packet there and says it is waking `tower`. With `gus` stopped first, as a box asleep
//! without announcing it, no box answers, and the status details say `tower went to sleep at
//! <time> (idle)`. It runs both cases in English and in Brazilian Portuguese.
//!
//! `just e2e-box-sleep` builds the debug application and runs it; it writes a screenshot of each
//! state, and on failure the page's accessibility tree, beside the servers' logs, under the
//! directory its first argument names, `.artifacts/box-sleep-check/` by default.

use std::{
    fs,
    io::{BufRead as _, BufReader, PipeReader, Read as _},
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result, bail, ensure};
use mimux_benchmarks::custom_report;
use mimux_browser_benchmarks::{
    app::{self, ServerOptions, ServerProcess},
    browser::{self, Engine},
};
use mimux_client::{MimuxClient, request};
use playwright_rs::{
    expect,
    protocol::{FetchOptions, FulfillOptions, GrantPermissionsOptions, Page, Route},
};
use tokio::sync::mpsc;
use zbus::object_server::SignalEmitter;

/// The app must have left `tower` within this of its announcement, well below the two failed
/// checks over 8 s that confirm an outage the box did not announce.
const MOVE_MAX: Duration = Duration::from_secs(4);
/// `tower` must let its machine go within this, its bound on the announcement.
const HOLD_MAX: Duration = Duration::from_millis(1_500);
const SETTLE: Duration = Duration::from_millis(600);
const WAIT_MAX: Duration = Duration::from_secs(20);
const LOGIND_PATH: &str = "/org/freedesktop/login1";

/// Fails every connection as `ssh` does when the host does not answer, so neither box reaches
/// the other's Mimux.
const SSH: &str =
    "#!/bin/sh\necho 'ssh: connect to host port 22: Connection timed out' >&2\nexit 255\n";
/// `gus`'s networks as the stand-in file lists them: loopback, behind a gateway whose card address
/// is `tower`'s home gateway, so wake packets stay on this machine.
const GUS_NETWORKS: &str = "lo 127.0.0.1 127.255.255.255 02:00:00:00:00:01\n";
/// Fails as a box whose `tailscaled` does not run.
const TAILSCALE: &str = "#!/bin/sh\necho 'failed to connect to local tailscaled' >&2\nexit 1\n";
/// Says GNOME suspends after an hour without input, on the charger and on battery.
const GSETTINGS: &str = "#!/bin/sh\ncase \"$3\" in\n  sleep-inactive-*-type) echo \"'suspend'\" ;;\n  sleep-inactive-*-timeout) echo 3600 ;;\n  *) exit 1 ;;\nesac\n";

#[tokio::main]
async fn main() -> Result<()> {
    if let Some(reason) = app::built_app_missing_reason() {
        bail!(reason);
    }
    ensure!(
        Engine::from_env()? == Engine::Chromium,
        "the check needs Chromium: the notice reaches the app over WebTransport"
    );
    let started = Instant::now();
    let artifacts = match std::env::args_os().nth(1) {
        Some(directory) => PathBuf::from(directory),
        None => custom_report::workspace_root()?.join(".artifacts/box-sleep-check"),
    };
    fs::create_dir_all(&artifacts)?;
    for words in [&ENGLISH, &BRAZILIAN_PORTUGUESE] {
        let locale = words.browser_locale.unwrap_or("en");
        let moved_after = Check::run(&artifacts, words, Others::Awake).await?;
        println!("{locale}: the app left tower {moved_after:?} after it announced its sleep");
        let gone_after = Check::run(&artifacts, words, Others::Asleep).await?;
        println!(
            "{locale}: with gus asleep too, the app said why tower went {gone_after:?} after it \
             announced its sleep"
        );
    }
    println!(
        "the app left a box that announced its sleep at once and said why, in {:.1?}",
        started.elapsed()
    );
    Ok(())
}

/// The language the browser asks the app for, with what the app says in it.
struct Words {
    /// Names the screenshots; empty for English.
    suffix: &'static str,
    browser_locale: Option<&'static str>,
    moved_starts: &'static str,
    moved_ends: &'static str,
    moved_details: &'static str,
    /// What the details say once no box answers, around the time tower went to sleep.
    gone_starts: &'static str,
    gone_ends: &'static str,
    asleep: &'static str,
    wake: &'static str,
    waking: &'static str,
}

/// Whether `gus` answers when `tower` announces its sleep.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Others {
    Awake,
    /// `gus` went to sleep before `tower`, without announcing it.
    Asleep,
}

impl Others {
    /// Where a server's log goes for this case, in `words`' language.
    fn log_path(self, artifacts: &Path, server: &str, words: &Words) -> PathBuf {
        let case = match self {
            Self::Awake => "",
            Self::Asleep => "-gus-asleep",
        };
        artifacts.join(format!("{server}{case}{}.log", words.suffix))
    }
}

const ENGLISH: Words = Words {
    suffix: "",
    browser_locale: None,
    moved_starts: "tower went to sleep at ",
    moved_ends: " (idle), using gus",
    moved_details: "so Mimux continues on gus",
    gone_starts: "tower went to sleep at ",
    gone_ends: " (idle). It reconnects once tower",
    asleep: "Asleep or off",
    wake: "Wake tower",
    waking: "Waking tower… usually about 30 s",
};

const BRAZILIAN_PORTUGUESE: Words = Words {
    suffix: "-pt-br",
    browser_locale: Some("pt-BR"),
    moved_starts: "tower entrou em suspensão às ",
    moved_ends: " por inatividade, usando gus",
    moved_details: "então o Mimux continua em gus",
    gone_starts: "tower entrou em suspensão às ",
    gone_ends: " por inatividade. Ele reconecta quando tower",
    asleep: "Em suspensão ou desligado",
    wake: "Acordar tower",
    waking: "Acordando tower… costuma levar uns 30 s",
};

struct Check<'run> {
    tower: &'run ServerProcess,
    artifacts: &'run Path,
    words: &'run Words,
    others: Others,
}

impl Check<'_> {
    /// Runs the check in `words`' language with `gus` as `others` says, returning how soon the
    /// app left `tower`, or said why it did when no box answers.
    async fn run(artifacts: &Path, words: &Words, others: Others) -> Result<Duration> {
        let directory = tempfile::tempdir()?;
        let mut bus = FakeBus::start(&directory.path().join("bus")).await?;
        let tools = directory.path().join("bin");
        fs::create_dir_all(&tools)?;
        for (name, script) in [
            ("ssh", SSH),
            ("tailscale", TAILSCALE),
            ("gsettings", GSETTINGS),
        ] {
            let path = tools.join(name);
            fs::write(&path, script)?;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755))?;
        }
        let path = std::env::join_paths(std::iter::once(tools.clone()).chain(
            std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()),
        ))?;

        let tower_database = directory.path().join("tower.db");
        joined_database(&tower_database, "gus").await?;
        let tower = app::start(ServerOptions {
            machine_name: Some("tower".to_owned()),
            config: Some("hosts = [\"gus\"]\n".to_owned()),
            database: Some(tower_database),
            environment: vec![
                ("PATH".to_owned(), path.clone()),
                (
                    "DBUS_SYSTEM_BUS_ADDRESS".to_owned(),
                    bus.address.clone().into(),
                ),
                (
                    "DBUS_SESSION_BUS_ADDRESS".to_owned(),
                    bus.address.clone().into(),
                ),
            ],
            log_path: Some(others.log_path(artifacts, "tower", words)),
            ..ServerOptions::default()
        })
        .await?;
        let machine_held = bus.delay_inhibitor().await?;
        let credential = pair_device(&tower).await?;
        let gus_database = directory.path().join("gus.db");
        snapshot_as_peer(&tower, &gus_database, "tower").await?;
        let gus_networks = directory.path().join("gus-networks");
        fs::write(&gus_networks, GUS_NETWORKS)?;
        let gus = app::start(ServerOptions {
            machine_name: Some("gus".to_owned()),
            config: Some(
                "hosts = [\"tower\"]\n\
                 wake = { tower = { mac = \"02:00:00:00:00:aa\", home_gateway_mac = \"02:00:00:00:00:01\" } }\n"
                    .to_owned(),
            ),
            database: Some(gus_database),
            environment: vec![("PATH".to_owned(), path)],
            arguments: vec![
                "--local-networks-file".to_owned(),
                gus_networks.display().to_string(),
            ],
            log_path: Some(others.log_path(artifacts, "gus", words)),
            ..ServerOptions::default()
        })
        .await?;

        let session = match words.browser_locale {
            None => browser::open().await?,
            Some(locale) => browser::open_with(|options| options.locale(locale.to_owned())).await?,
        };
        allow_loopback_peer(&session, &tower, &gus).await?;
        let check = Check {
            tower: &tower,
            artifacts,
            words,
            others,
        };
        let outcome = check
            .on_the_phone(&session.page, &bus, machine_held, &credential, &gus)
            .await;
        check.keep_failure(&session.page, outcome.is_err()).await;
        session.close().await?;
        drop(gus);
        drop(tower);
        outcome
    }

    async fn on_the_phone(
        &self,
        page: &Page,
        bus: &FakeBus,
        machine_held: Inhibitor,
        credential: &str,
        gus: &ServerProcess,
    ) -> Result<Duration> {
        let words = self.words;
        page.goto(&self.tower.url("/manifest.webmanifest"), None)
            .await?;
        let boxes = format!("{} tower\n{} gus", self.tower.origin(), gus.origin());
        // Stands in for an app paired with tower that learned gus from the workspace before;
        // no binding writes another origin's storage before the app reads it.
        page.evaluate::<_, ()>(
            "([credential, boxes, gateway]) => { \
             localStorage.setItem('mimux.device.credential', credential); \
             localStorage.setItem('mimux.boxes.v1', boxes); \
             localStorage.setItem('mimux.gateway', gateway); }",
            Some(&(credential, boxes, self.tower.origin())),
        )
        .await?;
        page.goto(&self.tower.url("/"), None).await?;
        self.wait_for_log("WebTransport connection opened")
            .await
            .context("the app streams from tower before it sleeps")?;
        tokio::time::sleep(SETTLE).await;
        let _gus_asleep = match self.others {
            Others::Awake => None,
            Others::Asleep => Some(Suspended::new(gus)?),
        };

        let released = tokio::spawn(machine_held.released());
        let announced = Instant::now();
        bus.prepare_for_sleep(true).await?;
        let mark = page.locator(r#"[data-testid="connection-status"]"#);
        if self.others == Others::Asleep {
            return self
                .with_no_box_answering(page, &mark, announced, released)
                .await;
        }
        expect(mark.clone())
            .with_timeout(MOVE_MAX)
            .to_have_attribute("data-state", "moved-from")
            .await
            .context("the app moved off tower at once")?;
        let moved_after = announced.elapsed();
        let held_for = released.await??;
        ensure!(
            held_for < HOLD_MAX,
            "tower held its machine {held_for:?} while it told the app"
        );
        // The machine suspends once tower lets it go, and stops answering.
        let _asleep = Suspended::new(self.tower)?;
        let label = mark.get_attribute("aria-label").await?.unwrap_or_default();
        ensure!(
            label.starts_with(words.moved_starts) && label.ends_with(words.moved_ends),
            "the status mark says {label:?} of a tower that announced its sleep"
        );
        self.screenshot(page, "moved-status-mark").await?;
        mark.click(None).await?;
        expect(page.locator(".connection-status-details .connection-description"))
            .to_contain_text(words.moved_details)
            .await
            .context("the status details say the app continues on gus")?;
        let tower = page.locator(r#"[data-testid="home-phone-computer"][data-computer="tower"]"#);
        expect(tower.clone())
            .with_timeout(WAIT_MAX)
            .to_contain_text(words.asleep)
            .await
            .context("the computer card reflects tower's sleep announcement")?;
        let wake = tower.locator(r#"[data-testid="host-wake"]"#);
        expect(wake.clone())
            .with_timeout(WAIT_MAX)
            .to_have_text(words.wake)
            .await
            .context("the status details offer to wake tower once gus lists it not answering")?;
        self.screenshot(page, "moved-status-details").await?;
        wake.click(None).await?;
        let status = tower.locator(r#"[data-testid="home-phone-waking"]"#);
        expect(status.clone())
            .with_timeout(WAIT_MAX)
            .to_be_visible()
            .await
            .context("gus sent tower's wake packet")?;
        expect(status)
            .to_contain_text(words.waking)
            .await
            .context("the status details say the app is waking tower")?;
        self.screenshot(page, "moved-waking-details").await?;
        Ok(moved_after)
    }

    /// Checks that, with gus asleep too, the status says no box answers and its details say
    /// tower went to sleep and why, returning how soon after tower announced it.
    async fn with_no_box_answering(
        &self,
        page: &Page,
        mark: &playwright_rs::protocol::Locator,
        announced: Instant,
        released: tokio::task::JoinHandle<Result<Duration>>,
    ) -> Result<Duration> {
        let words = self.words;
        let held_for = released.await??;
        ensure!(
            held_for < HOLD_MAX,
            "tower held its machine {held_for:?} while it told the app"
        );
        // The machine suspends once tower lets it go, and stops answering.
        let _asleep = Suspended::new(self.tower)?;
        expect(mark.clone())
            .with_timeout(WAIT_MAX)
            .to_have_attribute("data-state", "computers-went-away")
            .await
            .context("the app says no computer answers")?;
        let gone_after = announced.elapsed();
        self.screenshot(page, "gone-status-mark").await?;
        mark.click(None).await?;
        let description = page.locator(".connection-status-details .connection-description");
        for part in [words.gone_starts, words.gone_ends] {
            expect(description.clone())
                .to_contain_text(part)
                .await
                .with_context(|| format!("the status details say {part:?}"))?;
        }
        self.screenshot(page, "gone-status-details").await?;
        Ok(gone_after)
    }

    async fn wait_for_log(&self, message: &str) -> Result<()> {
        let log = self.others.log_path(self.artifacts, "tower", self.words);
        let deadline = Instant::now() + WAIT_MAX;
        while Instant::now() < deadline {
            if fs::read_to_string(&log)
                .unwrap_or_default()
                .contains(message)
            {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        bail!("tower's log at {} never said {message:?}", log.display())
    }

    async fn screenshot(&self, page: &Page, name: &str) -> Result<()> {
        // Lets drawers and dialogs finish opening, so the picture shows them at rest.
        tokio::time::sleep(SETTLE).await;
        page.screenshot_to_file(
            &self
                .artifacts
                .join(format!("{name}{}.png", self.words.suffix)),
            None,
        )
        .await?;
        Ok(())
    }

    async fn keep_failure(&self, page: &Page, failed: bool) {
        if !failed {
            return;
        }
        let suffix = self.words.suffix;
        let _ = page
            .screenshot_to_file(&self.artifacts.join(format!("failure{suffix}.png")), None)
            .await;
        if let Ok(tree) = page.aria_snapshot(None).await {
            let _ = fs::write(
                self.artifacts
                    .join(format!("failure{suffix}-accessibility.yaml")),
                tree,
            );
        }
    }
}

async fn allow_loopback_peer(
    session: &browser::Session,
    tower: &ServerProcess,
    gus: &ServerProcess,
) -> Result<()> {
    // Chromium treats an intercepted navigation as a public page, even on loopback.
    session
        .context
        .grant_permissions(
            &["local-network-access"],
            GrantPermissionsOptions::default().origin(tower.origin()),
        )
        .await?;
    let peer = gus.origin();
    session
        .context
        .route(&tower.url("/"), move |route| {
            let peer = peer.clone();
            async move { serve_shell_for_loopback_peer(route, &peer).await }
        })
        .await?;
    Ok(())
}

/// The tailnet serves the other box over HTTPS. Admit the check's plain HTTP loopback
/// peer on its own port in the shell's connect-src, keeping its other restrictions.
async fn serve_shell_for_loopback_peer(route: Route, peer: &str) -> playwright_rs::Result<()> {
    let shell = route
        .fetch(
            FetchOptions::builder()
                .headers(std::collections::HashMap::from([(
                    "accept-encoding".to_owned(),
                    "identity".to_owned(),
                )]))
                .build(),
        )
        .await?;
    let headers = shell
        .headers()
        .iter()
        .map(|(name, value)| {
            let value = if name.eq_ignore_ascii_case("content-security-policy") {
                value.replacen("connect-src ", &format!("connect-src {peer} "), 1)
            } else {
                value.clone()
            };
            (name.clone(), value)
        })
        .collect();
    route
        .fulfill(
            FulfillOptions::builder()
                .status(shell.status())
                .headers(headers)
                .body(shell.body().to_vec())
                .build(),
        )
        .await
}

/// Holds a server stopped as a suspended machine's processes are, until dropped.
struct Suspended(i32);

impl Suspended {
    fn new(server: &ServerProcess) -> Result<Self> {
        let pid = i32::try_from(server.pid().context("the server is not running")?)?;
        // SAFETY: `kill` only signals the server process this check started.
        ensure!(
            unsafe { libc::kill(pid, libc::SIGSTOP) } == 0,
            "stopping the server failed"
        );
        Ok(Self(pid))
    }
}

impl Drop for Suspended {
    fn drop(&mut self) {
        // SAFETY: as above, resuming the stopped server so it can shut down.
        unsafe {
            libc::kill(self.0, libc::SIGCONT);
        }
    }
}

/// Pairs a device with `server`, returning the credential the app sends every box.
async fn pair_device(server: &ServerProcess) -> Result<String> {
    let grant = server
        .client()
        .await?
        .connections()
        .issue_pairing_credential(request(mimux_wire::pb::IssuePairingCredentialRequest {
            origin: server.origin(),
            passcode: None,
        }))
        .await?
        .into_inner();
    let mut exchange = request(mimux_wire::pb::PairDeviceRequest {
        credential: grant.credential,
        label: "Box sleep check browser".to_owned(),
        credential_in_response: true,
    });
    exchange
        .metadata_mut()
        .insert("origin", server.origin().parse()?);
    let paired = MimuxClient::connect(server.origin())
        .await?
        .connections()
        .pair_device(exchange)
        .await?
        .into_inner();
    ensure!(
        !paired.device_credential.is_empty(),
        "pairing returned no device credential"
    );
    Ok(paired.device_credential)
}

/// A migrated database at `path` that has joined `peer`.
async fn joined_database(path: &Path, peer: &str) -> Result<()> {
    let migration = mimux_infra::db::build_migration_pool(path).await?;
    mimux_infra::db::migrate_database(path, &migration).await?;
    migration.close().await;
    let pool = mimux_infra::db::build_runtime_pool(path).await?;
    sqlx::query("INSERT INTO replica_peer (peer_machine, sync_rev, joined_at) VALUES (?1, 0, 0)")
        .bind(peer)
        .execute(&pool)
        .await?;
    pool.close().await;
    Ok(())
}

/// A copy of `server`'s database at `path`, joined to `peer` in place of the peers it joined, as
/// another box of its workspace holds it, with the same paired devices.
async fn snapshot_as_peer(server: &ServerProcess, path: &Path, peer: &str) -> Result<()> {
    let database = mimux_infra::db::database_path_in(server.data_home());
    let pool = mimux_infra::db::build_runtime_pool(&database).await?;
    sqlx::query("VACUUM INTO ?1")
        .bind(path.to_string_lossy().into_owned())
        .execute(&pool)
        .await?;
    pool.close().await;
    let pool = mimux_infra::db::build_runtime_pool(path).await?;
    sqlx::query("UPDATE replica_peer SET peer_machine = ?1")
        .bind(peer)
        .execute(&pool)
        .await?;
    pool.close().await;
    Ok(())
}

/// An inhibitor a server took, with the read end of the file logind handed it.
struct Inhibitor {
    who: String,
    mode: String,
    file: PipeReader,
}

impl Inhibitor {
    /// Waits until nothing holds the inhibitor, returning how long that took.
    async fn released(self) -> Result<Duration> {
        let started = Instant::now();
        let mut file = self.file;
        let read = tokio::task::spawn_blocking(move || file.read(&mut [0; 1]));
        let read = tokio::time::timeout(WAIT_MAX, read)
            .await
            .context("tower kept its inhibitor")???;
        ensure!(read == 0, "the inhibitor file carried data");
        Ok(started.elapsed())
    }
}

struct Manager {
    inhibitors: mpsc::UnboundedSender<Inhibitor>,
    lid_closed: bool,
    delay_max: Duration,
}

#[zbus::interface(name = "org.freedesktop.login1.Manager")]
impl Manager {
    fn inhibit(
        &self,
        what: String,
        who: String,
        why: String,
        mode: String,
    ) -> zbus::fdo::Result<zbus::zvariant::OwnedFd> {
        let (reader, writer) =
            std::io::pipe().map_err(|error| zbus::fdo::Error::Failed(error.to_string()))?;
        drop((what, why));
        self.inhibitors
            .send(Inhibitor {
                who,
                mode,
                file: reader,
            })
            .map_err(|error| zbus::fdo::Error::Failed(error.to_string()))?;
        Ok(std::os::fd::OwnedFd::from(writer).into())
    }

    #[zbus(property)]
    fn lid_closed(&self) -> bool {
        self.lid_closed
    }

    #[zbus(property, name = "InhibitDelayMaxUSec")]
    fn inhibit_delay_max(&self) -> u64 {
        u64::try_from(self.delay_max.as_micros()).unwrap_or(u64::MAX)
    }

    #[zbus(signal)]
    async fn prepare_for_sleep(emitter: &SignalEmitter<'_>, start: bool) -> zbus::Result<()>;
}

/// Stands in for GNOME's idle monitor, reporting how long nobody used the keyboard.
struct IdleMonitor {
    idle: Duration,
}

#[zbus::interface(name = "org.gnome.Mutter.IdleMonitor")]
impl IdleMonitor {
    fn get_idletime(&self) -> u64 {
        u64::try_from(self.idle.as_millis()).unwrap_or(u64::MAX)
    }
}

/// A private `dbus-daemon` at a path, serving a stand-in logind and GNOME idle monitor.
struct FakeBus {
    daemon: Child,
    address: String,
    connection: zbus::Connection,
    inhibitors: mpsc::UnboundedReceiver<Inhibitor>,
}

impl FakeBus {
    async fn start(directory: &Path) -> Result<Self> {
        fs::create_dir_all(directory)?;
        let configuration = directory.join("bus.conf");
        fs::write(
            &configuration,
            format!(
                r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>custom</type>
  <listen>unix:path={}</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow user="*"/>
    <allow own="*"/>
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
  </policy>
</busconfig>
"#,
                directory.join("bus").display()
            ),
        )?;
        let mut daemon = Command::new("dbus-daemon")
            .arg(format!("--config-file={}", configuration.display()))
            .args(["--nofork", "--print-address=1"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("starting dbus-daemon")?;
        let mut address = String::new();
        BufReader::new(daemon.stdout.take().context("dbus-daemon has no output")?)
            .read_line(&mut address)?;
        let address = address.trim().to_owned();
        let (inhibitors, received) = mpsc::unbounded_channel();
        let connection = zbus::connection::Builder::address(address.as_str())?
            .name("org.freedesktop.login1")?
            .name("org.gnome.Mutter.IdleMonitor")?
            .serve_at(
                LOGIND_PATH,
                Manager {
                    inhibitors,
                    lid_closed: false,
                    delay_max: Duration::from_secs(5),
                },
            )?
            .serve_at(
                "/org/gnome/Mutter/IdleMonitor/Core",
                IdleMonitor {
                    idle: Duration::from_hours(1),
                },
            )?
            .build()
            .await?;
        Ok(Self {
            daemon,
            address,
            connection,
            inhibitors: received,
        })
    }

    /// The next `delay` inhibitor a server took.
    async fn delay_inhibitor(&mut self) -> Result<Inhibitor> {
        let inhibitor = tokio::time::timeout(WAIT_MAX, next_delay_inhibitor(&mut self.inhibitors))
            .await
            .context("tower took no delay inhibitor")??;
        ensure!(
            inhibitor.who == "mimux",
            "{} took the delay inhibitor",
            inhibitor.who
        );
        Ok(inhibitor)
    }

    async fn prepare_for_sleep(&self, start: bool) -> Result<()> {
        let manager = self
            .connection
            .object_server()
            .interface::<_, Manager>(LOGIND_PATH)
            .await?;
        Manager::prepare_for_sleep(manager.signal_emitter(), start).await?;
        Ok(())
    }
}

/// The next `delay` inhibitor among `inhibitors`, skipping the `block` ones agents take.
async fn next_delay_inhibitor(
    inhibitors: &mut mpsc::UnboundedReceiver<Inhibitor>,
) -> Result<Inhibitor> {
    loop {
        let inhibitor = inhibitors
            .recv()
            .await
            .context("the stand-in logind stopped")?;
        if inhibitor.mode == "delay" {
            return Ok(inhibitor);
        }
    }
}

impl Drop for FakeBus {
    fn drop(&mut self) {
        let _ = self.daemon.kill();
        let _ = self.daemon.wait();
    }
}
