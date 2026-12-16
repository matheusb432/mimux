//! Checks, in headless Chromium at phone size, the app's home phone screen against a home
//! phone's wake relay as mimux-android runs it, on the loopback address in front of stand-in
//! surroundings ([`home_phone_relay`]), with an isolated server whose configuration names that
//! relay and whose answers carry the certificates it read from the relay.
//!
//! While the server answers, Connections' computers card opens the screen in the app, which reaches
//! the relay over WebTransport by the certificates the server handed on and shows tower asleep with
//! its Wake and gus awake; its back returns to Connections. Once the server goes silent, the status
//! mark opens the same screen, which still reaches the relay. Wake sends tower's packets
//! and shows its progress, and tower answering shows how long it took. With the phone away from the
//! home Wi-Fi the screen says so and disables Wake. With the relay gone the screen says it cannot
//! reach the phone and offers Try again and the relay's own page; with the page's clock past every
//! certificate it keeps, the screen says the certificates are out of date and offers the relay's
//! own page. It runs in English with a light theme and in Brazilian Portuguese with a dark one.
//!
//! `just e2e-home-phone` builds the debug application and runs it; it writes a screenshot of each
//! state, and on failure the page's accessibility tree, under the directory its first argument
//! names, `.artifacts/home-phone-check/` by default.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context as _, Result, bail, ensure};
use jiff::Timestamp;
use mimux_benchmarks::custom_report;
use mimux_browser_benchmarks::{
    app::{self, ServerOptions, ServerProcess},
    browser::{self, Engine, Session},
    home_phone_relay::{GUS, HomePhoneRelay, PhoneComputer, TOWER, relay_certificates_end},
};
use mimux_models::connections::ConnectionOrigin;
use playwright_rs::{
    expect,
    protocol::{
        AriaRole, ClockInstallOptions, GetByRoleOptions, LocalStorageItem, Locator, Origin, Page,
        StorageState,
    },
};

const CONNECTIONS_PATH: &str = "/settings/connections";
const HOME_PHONE_PATH: &str = "/home-phone";
const STATUS_MARK: &str = r#"[data-testid="connection-status"]"#;
const STATUS_DETAILS: &str = ".connection-status-details";
const WORKSPACE_BOXES: &str = r#"[data-testid="workspace-boxes"]"#;
const HOME_PHONE_LINK: &str = r#"[data-testid="home-phone-link"]"#;
const HOME_PHONE: &str = r#"[data-testid="home-phone"]"#;
const HOME_PHONE_CONNECTION: &str = r#"[data-testid="home-phone-connection"]"#;
const HOME_PHONE_RETRY: &str = r#"[data-testid="home-phone-retry"]"#;
const HOME_PHONE_NETWORK_NOTICE: &str = r#"[data-testid="home-phone-network-notice"]"#;
const HOME_PHONE_WAKE: &str = r#"[data-testid="home-phone-wake"]"#;
const HOME_PHONE_WAKING: &str = r#"[data-testid="home-phone-waking"]"#;
const HOME_PHONE_COMPUTER: &str = r#"[data-testid="home-phone-computer"]"#;
const HOME_PHONE_RELAY_PAGE: &str = r#"[data-testid="home-phone-relay-page"]"#;
const APP_BAR_TITLE: &str = r#"[data-testid="app-bar-title"]"#;
const THEME_STORAGE_KEY: &str = "mimux.theme";
/// How long the app may take to hold a silent server as not answering.
const SILENCE_NOTICED_MAX: Duration = Duration::from_secs(90);
/// How long a session to the relay may take to open, or to count as lost once the relay goes.
const RELAY_SESSION_WAIT_MAX: Duration = Duration::from_secs(20);
/// How long the relay may take to see a computer's new state through the page's reads.
const RELAY_STATE_WAIT_MAX: Duration = Duration::from_secs(20);
const SETTLE: Duration = Duration::from_millis(600);
/// How long Wake's packets may take to leave once the screen shows the computer waking, since the
/// relay answers before its own thread sends them.
const WAKE_PACKET_WAIT_MAX: Duration = Duration::from_secs(2);
const WAKE_PACKET_POLL_INTERVAL: Duration = Duration::from_millis(50);

#[tokio::main]
async fn main() -> Result<()> {
    if let Some(reason) = app::built_app_missing_reason() {
        bail!(reason);
    }
    ensure!(
        Engine::from_env()? == Engine::Chromium,
        "the check needs Chromium: the home phone screen reaches the relay over WebTransport"
    );
    let started = Instant::now();
    let artifacts = match std::env::args_os().nth(1) {
        Some(directory) => PathBuf::from(directory),
        None => custom_report::workspace_root()?.join(".artifacts/home-phone-check"),
    };
    fs::create_dir_all(&artifacts)?;
    for words in [&ENGLISH, &BRAZILIAN_PORTUGUESE] {
        run(&artifacts, words).await?;
    }
    println!(
        "the home phone screen reached the relay, woke tower, and fell back to the relay's page, in {:.1?}",
        started.elapsed()
    );
    Ok(())
}

/// The language and theme a run asks the app for, with what the app says in it.
struct Words {
    /// Names the screenshots.
    suffix: &'static str,
    browser_locale: Option<&'static str>,
    theme: &'static str,
    wake_relay: &'static str,
    back: &'static str,
    settings: &'static str,
    title: &'static str,
    connected: &'static str,
    unreachable: &'static str,
    certificates_stale: &'static str,
    asleep: &'static str,
    awake: &'static str,
    wake_tower: &'static str,
    waking_tower: &'static str,
    woke_in: &'static str,
    not_on_home_wifi: &'static str,
    relay_page: &'static str,
}

const ENGLISH: Words = Words {
    suffix: "-en-light",
    browser_locale: None,
    theme: "paper",
    wake_relay: "Wake a computer",
    back: "Back",
    settings: "Settings",
    title: "Computers",
    connected: "Connected",
    unreachable: "Can't reach the home phone",
    certificates_stale: "The phone's certificates are out of date. Open Mimux while a computer answers.",
    asleep: "Asleep or off",
    awake: "Awake",
    wake_tower: "Wake tower",
    waking_tower: "Waking tower… usually about 30 s",
    woke_in: "Woke in ",
    not_on_home_wifi: "The phone is not on the home Wi-Fi",
    relay_page: "Open the home phone's page",
};

const BRAZILIAN_PORTUGUESE: Words = Words {
    suffix: "-pt-br-dark",
    browser_locale: Some("pt-BR"),
    theme: "mimux",
    wake_relay: "Acordar um computador",
    back: "Voltar",
    settings: "Configurações",
    title: "Computadores",
    connected: "Conectado",
    unreachable: "Não foi possível alcançar o celular de casa",
    certificates_stale: "Os certificados do celular estão desatualizados. Abra o Mimux enquanto um computador responde.",
    asleep: "Em suspensão ou desligado",
    awake: "Ligado",
    wake_tower: "Acordar tower",
    waking_tower: "Acordando tower… costuma levar uns 30 s",
    woke_in: "Acordou em ",
    not_on_home_wifi: "O celular está fora do Wi-Fi de casa",
    relay_page: "Abrir a página do celular de casa",
};

/// A relay admitting the page of a server whose configuration names it, and a browser paired with
/// that server.
async fn run(artifacts: &Path, words: &Words) -> Result<()> {
    let port = app::free_tcp_port()?;
    let page_origin = format!("http://127.0.0.1:{port}");
    let relay = HomePhoneRelay::start(ConnectionOrigin::parse(&page_origin)?)?;
    let server = app::start(ServerOptions {
        port: Some(port),
        machine_name: Some(GUS.name.to_owned()),
        config: Some(format!("wake_relay = \"{}\"\n", relay.page())),
        log_path: Some(artifacts.join(format!("home-phone-server{}.log", words.suffix))),
        ..ServerOptions::default()
    })
    .await?;
    let certificates_end = relay_certificates_end(&server).await?;
    let session = open_browser(&page_origin, words).await?;
    let mut check = Check {
        server: &server,
        relay_page: relay.page(),
        relay: Some(relay),
        session: &session,
        artifacts,
        words,
    };
    let outcome = check.run(certificates_end).await;
    signal_server(&server, "-CONT");
    keep_failure(&session.page, artifacts, words, outcome.is_err()).await;
    drop(check);
    session.close().await?;
    outcome
}

/// Opens a phone-sized browser in the run's language whose app starts in the run's theme, on a
/// clock the check can move.
async fn open_browser(page_origin: &str, words: &Words) -> Result<Session> {
    let theme = StorageState::default().origins(vec![Origin::new(
        page_origin,
        vec![LocalStorageItem::new(THEME_STORAGE_KEY, words.theme)],
    )]);
    let session = browser::open_with(|options| {
        let options = options.storage_state(theme);
        match words.browser_locale {
            Some(locale) => options.locale(locale.to_owned()),
            None => options,
        }
    })
    .await?;
    session
        .context
        .clock()
        .install(ClockInstallOptions::default().time(unix_ms(SystemTime::now())?))
        .await?;
    Ok(session)
}

struct Check<'run> {
    server: &'run ServerProcess,
    /// The relay's page, which the screen offers once it cannot open a session.
    relay_page: String,
    /// Dropped to stop the relay.
    relay: Option<HomePhoneRelay>,
    session: &'run Session,
    artifacts: &'run Path,
    words: &'run Words,
}

impl Check<'_> {
    async fn run(&mut self, certificates_end: Timestamp) -> Result<()> {
        // The relay cannot see the server that the app is using.
        self.relay()?.set_awake(GUS, false);
        self.open_from_connections().await?;
        self.open_while_nothing_answers().await?;
        self.wake_tower().await?;
        self.away_from_home().await?;
        self.without_relay().await?;
        self.past_the_certificates(certificates_end).await
    }

    /// Connections' computers card opens the screen, which shows the relay's computers, and its
    /// back returns there.
    async fn open_from_connections(&self) -> Result<()> {
        let page = &self.session.page;
        self.server.authorize(page).await?;
        page.goto(&self.server.url(CONNECTIONS_PATH), None).await?;
        let link = page.locator(format!("{WORKSPACE_BOXES} {HOME_PHONE_LINK}"));
        expect_in_app_link(&link, self.words, "Connections' computers card").await?;
        self.screenshot("connections").await?;
        link.click(None).await?;
        self.expect_screen().await?;
        self.expect_connected().await?;
        self.expect_computer(TOWER, self.words.asleep).await?;
        self.expect_computer(GUS, self.words.awake)
            .await
            .context("the answering server stays awake even while the phone cannot see it")?;
        expect(self.wake_button(TOWER))
            .to_have_text(self.words.wake_tower)
            .await
            .context("tower, asleep, offers Wake")?;
        expect(self.wake_button(TOWER)).to_be_enabled().await?;
        expect(self.wake_button(GUS))
            .to_have_count(0)
            .await
            .context("gus, awake, offers no Wake")?;
        self.screenshot("home-phone").await?;
        self.back().await?;
        expect(page.locator(WORKSPACE_BOXES))
            .to_be_visible()
            .await
            .context("the home phone screen's back returns to Connections")?;
        // Settings' app bar shows the connection status once a box stops answering.
        self.back().await?;
        expect(page.locator(APP_BAR_TITLE))
            .to_have_text(self.words.settings)
            .await
            .context("Connections' back returns to Settings")?;
        Ok(())
    }

    /// With the server silent, the status details open the screen, which still reaches the relay.
    async fn open_while_nothing_answers(&self) -> Result<()> {
        let page = &self.session.page;
        signal_server(self.server, "-STOP");
        expect(page.locator(STATUS_MARK))
            .with_timeout(SILENCE_NOTICED_MAX)
            .to_have_attribute("data-state", "nothing-answers")
            .await
            .context("with the only box silent, the mark says no computer answers")?;
        self.open_from_status(true).await?;
        self.expect_connected()
            .await
            .context("the home phone screen reaches the relay while no computer answers")?;
        self.expect_computer(GUS, self.words.asleep).await?;
        self.expect_computer(TOWER, self.words.asleep).await
    }

    async fn open_from_status(&self, screenshot: bool) -> Result<()> {
        let page = &self.session.page;
        page.locator(STATUS_MARK).click(None).await?;
        self.expect_screen().await?;
        expect(page.locator(STATUS_DETAILS)).to_be_visible().await?;
        if screenshot {
            self.screenshot("status-details").await?;
        }
        Ok(())
    }

    /// Wake sends tower's packets through the relay and shows its progress until tower answers.
    async fn wake_tower(&self) -> Result<()> {
        self.wake_button(TOWER).click(None).await?;
        let waking = self.computer(TOWER).locator(HOME_PHONE_WAKING);
        expect(waking.clone())
            .with_timeout(RELAY_STATE_WAIT_MAX)
            .to_contain_text(self.words.waking_tower)
            .await
            .context("Wake shows tower waking")?;
        expect(waking.get_by_role(AriaRole::Progressbar, None))
            .to_be_visible()
            .await
            .context("tower's wake shows its progress")?;
        let relay = self.relay()?;
        let packets_deadline = Instant::now() + WAKE_PACKET_WAIT_MAX;
        while relay.wake_packets_for(TOWER)? == 0 {
            ensure!(
                Instant::now() < packets_deadline,
                "Wake sent tower no packet through the relay"
            );
            tokio::time::sleep(WAKE_PACKET_POLL_INTERVAL).await;
        }
        ensure!(
            relay.wake_packets_for(GUS)? == 0,
            "Wake on tower sent gus a packet"
        );
        self.screenshot("waking").await?;
        relay.set_awake(TOWER, true);
        self.expect_computer(TOWER, self.words.awake)
            .await
            .context("tower answering shows it awake")?;
        expect(self.computer(TOWER).locator(".home-phone-computer-woke"))
            .to_contain_text(self.words.woke_in)
            .await
            .context("tower answering says how long it took to wake")?;
        self.screenshot("woke").await
    }

    /// Away from the home Wi-Fi the screen says so and disables Wake.
    async fn away_from_home(&self) -> Result<()> {
        let relay = self.relay()?;
        relay.set_awake(TOWER, false);
        relay.set_at_home(false)?;
        expect(self.session.page.locator(HOME_PHONE_NETWORK_NOTICE))
            .with_timeout(RELAY_STATE_WAIT_MAX)
            .to_contain_text(self.words.not_on_home_wifi)
            .await
            .context("the screen says the phone is away from the home Wi-Fi")?;
        self.expect_computer(TOWER, self.words.asleep).await?;
        expect(self.wake_button(TOWER))
            .to_be_disabled()
            .await
            .context("away from the home Wi-Fi, Wake is disabled")?;
        self.screenshot("away-from-home").await?;
        relay.set_at_home(true)
    }

    /// With the relay gone the screen says it cannot reach the phone and offers its page.
    async fn without_relay(&mut self) -> Result<()> {
        self.relay = None;
        let page = &self.session.page;
        expect(page.locator(HOME_PHONE_CONNECTION))
            .with_timeout(RELAY_SESSION_WAIT_MAX)
            .to_have_text(self.words.unreachable)
            .await
            .context("with the relay gone, the screen says it can't reach the phone")?;
        expect(page.locator(HOME_PHONE_RETRY))
            .to_be_visible()
            .await
            .context("an unreachable phone offers Try again")?;
        expect(page.locator(HOME_PHONE_COMPUTER))
            .to_have_count(0)
            .await
            .context("an unreachable phone shows no computer's old state")?;
        self.expect_relay_page().await?;
        self.screenshot("unreachable").await
    }

    /// With the page's clock past every certificate the app keeps, the screen says they are out
    /// of date and offers the relay's page.
    async fn past_the_certificates(&self, certificates_end: Timestamp) -> Result<()> {
        self.back().await?;
        let stale_at = certificates_end
            .checked_add(jiff::SignedDuration::from_hours(24))
            .context("a day past the relay's last certificate")?;
        self.session
            .context
            .clock()
            .set_system_time(u64::try_from(stale_at.as_millisecond())?)
            .await?;
        self.open_from_status(false).await?;
        expect(self.session.page.locator(HOME_PHONE_CONNECTION))
            .to_have_text(self.words.certificates_stale)
            .await
            .context("past every kept certificate, the screen says they are out of date")?;
        self.expect_relay_page().await?;
        self.screenshot("certificates-stale").await
    }

    fn relay(&self) -> Result<&HomePhoneRelay> {
        self.relay.as_ref().context("the relay was stopped")
    }

    async fn expect_screen(&self) -> Result<()> {
        let page = &self.session.page;
        expect(page.locator(HOME_PHONE))
            .to_be_visible()
            .await
            .context("the home phone link opens the home phone screen")?;
        ensure!(
            page.url().ends_with(HOME_PHONE_PATH),
            "the home phone screen has its own address in the app, not {}",
            page.url()
        );
        expect(page.locator(APP_BAR_TITLE))
            .to_have_text(self.words.title)
            .await
            .context("the home phone screen is titled")?;
        Ok(())
    }

    async fn expect_connected(&self) -> Result<()> {
        expect(self.session.page.locator(HOME_PHONE_CONNECTION))
            .with_timeout(RELAY_SESSION_WAIT_MAX)
            .to_have_text(self.words.connected)
            .await
            .context("the home phone screen opens a session to the relay")?;
        expect(self.session.page.locator(".home-phone-host"))
            .to_have_text("127.0.0.1")
            .await
            .context("the home phone screen names the relay's host")
    }

    fn computer(&self, computer: PhoneComputer) -> Locator {
        self.session.page.locator(format!(
            "{HOME_PHONE_COMPUTER}[data-computer=\"{}\"]",
            computer.name
        ))
    }

    fn wake_button(&self, computer: PhoneComputer) -> Locator {
        self.computer(computer).locator(HOME_PHONE_WAKE)
    }

    async fn expect_computer(&self, computer: PhoneComputer, tag: &str) -> Result<()> {
        expect(self.computer(computer).locator(".home-phone-computer-tag"))
            .with_timeout(RELAY_STATE_WAIT_MAX)
            .to_have_text(tag)
            .await
            .with_context(|| format!("{}'s card says {tag}", computer.name))
    }

    async fn expect_relay_page(&self) -> Result<()> {
        let link = self.session.page.locator(HOME_PHONE_RELAY_PAGE);
        expect(link.clone())
            .to_have_text(self.words.relay_page)
            .await
            .context("the screen offers the relay's own page")?;
        expect(link.clone())
            .to_have_attribute("href", &self.relay_page)
            .await
            .context("the relay's page link goes to the relay the server names")?;
        expect(link)
            .to_have_attribute("target", "_blank")
            .await
            .context("the relay's page opens outside the app")
    }

    /// Goes back from the home phone screen with its app bar's back.
    async fn back(&self) -> Result<()> {
        self.session
            .page
            .get_by_role(
                AriaRole::Button,
                Some(
                    GetByRoleOptions::default()
                        .name(self.words.back)
                        .exact(true),
                ),
            )
            .click(None)
            .await?;
        Ok(())
    }

    async fn screenshot(&self, name: &str) -> Result<()> {
        // Lets drawers and dialogs finish opening, so the picture shows them at rest.
        tokio::time::sleep(SETTLE).await;
        self.session
            .page
            .screenshot_to_file(
                &self
                    .artifacts
                    .join(format!("home-phone-{name}{}.png", self.words.suffix)),
                None,
            )
            .await?;
        Ok(())
    }
}

/// Checks that `link` opens the home phone screen in the app rather than in another browsing
/// context.
async fn expect_in_app_link(link: &Locator, words: &Words, scope: &str) -> Result<()> {
    expect(link.clone())
        .to_have_text(words.wake_relay)
        .await
        .with_context(|| format!("{scope} offers to wake through the home phone"))?;
    expect(link.clone())
        .to_have_attribute("href", HOME_PHONE_PATH)
        .await
        .with_context(|| format!("{scope} links to the home phone screen"))?;
    ensure!(
        link.get_attribute("target").await?.is_none(),
        "{scope} opens the home phone screen in the app"
    );
    Ok(())
}

fn signal_server(server: &ServerProcess, signal: &str) {
    if let Some(pid) = server.pid() {
        let _ = Command::new("kill")
            .args([signal, &pid.to_string()])
            .status();
    }
}

fn unix_ms(time: SystemTime) -> Result<u64> {
    Ok(u64::try_from(time.duration_since(UNIX_EPOCH)?.as_millis())?)
}

/// Keeps a failed run's screenshot and accessibility tree.
async fn keep_failure(page: &Page, artifacts: &Path, words: &Words, failed: bool) {
    if !failed {
        return;
    }
    let suffix = words.suffix;
    let _ = page
        .screenshot_to_file(
            &artifacts.join(format!("home-phone-failure{suffix}.png")),
            None,
        )
        .await;
    if let Ok(tree) = page.aria_snapshot(None).await {
        let _ = fs::write(
            artifacts.join(format!("home-phone-failure{suffix}-accessibility.yaml")),
            tree,
        );
    }
}
