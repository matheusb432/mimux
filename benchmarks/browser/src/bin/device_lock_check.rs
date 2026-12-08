//! Checks, in headless Chromium at phone size, a browser paired with a passcode against an
//! isolated server whose configuration names the home phone's wake relay, which mimux-android
//! runs on the loopback address in front of stand-in computers ([`home_phone_relay`]).
//!
//! The browser opens a pairing link whose code the server bound to a made-up passcode and pairs
//! through the app's pairing form; the app then shows the lock screen rather than the app, and has
//! forgotten the workspace places it kept before. Its Wake a computer shows the home phone's
//! computers in place, without the passcode, from the relay the server named to the locked device.
//! A wrong passcode says so; the right one opens the app, whose Connections, which the server
//! answers only for an unlocked device, marks the device as one that asks for a passcode. A reload
//! within the unlock's window stays unlocked, and the server refuses the device's credential sent
//! without the unlock while accepting it with the unlock. A return after the page's wall clock
//! moved past the hidden time the app allows shows the lock screen again, and wrong passcodes past
//! the server's limit say there were too many. It runs in English with a light
//! theme and in Brazilian Portuguese with a dark one.
//!
//! `just e2e-device-lock` builds the debug application and runs it; it writes a screenshot of each
//! state, and on failure the page's accessibility tree, under the directory its first argument
//! names, `.artifacts/device-lock-check/` by default.

use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context as _, Result, bail, ensure};
use mimux_benchmarks::custom_report;
use mimux_browser_benchmarks::{
    app::{self, ServerOptions, ServerProcess},
    browser::{self, Engine, Session},
    home_phone_relay::{HomePhoneRelay, TOWER, relay_certificates_end},
};
use mimux_client::{MimuxClient, RpcError, request};
use mimux_models::connections::{ConnectionOrigin, PairingGrant};
use mimux_wire::{
    device_lock::UNLOCK_HEADER,
    pb::{IssuePairingCredentialRequest, ListPairedDevicesRequest},
};
use playwright_rs::{
    expect,
    protocol::{
        AriaRole, ClockInstallOptions, GetByRoleOptions, LocalStorageItem, Locator, Origin, Page,
        StorageState,
    },
};

/// The passcode the check binds its pairing to, made up for it.
const PASSCODE: &str = "8642";
const WRONG_PASSCODE: &str = "1357";
const BROWSER_NAME: &str = "Check phone";
const CONNECTIONS_PATH: &str = "/settings/connections";
const DEVICE_LOCK: &str = r#"[data-testid="device-lock"]"#;
const DEVICE_LOCK_MESSAGE: &str = r#"[data-testid="device-lock-message"]"#;
const HOME_PHONE: &str = r#"[data-testid="home-phone"]"#;
const HOME_PHONE_CONNECTION: &str = r#"[data-testid="home-phone-connection"]"#;
const HOME_PHONE_COMPUTER: &str = r#"[data-testid="home-phone-computer"]"#;
const INSTALL_BEFORE_PAIRING: &str = r#"[data-testid="install-before-pairing"]"#;
const PAIRED_DEVICE_PASSCODE: &str = r#"[data-testid="paired-device-passcode"]"#;
const THEME_STORAGE_KEY: &str = "mimux.theme";
const MARKER_STORAGE_KEY: &str = "mimux.device.passcode.v1";
const CREDENTIAL_STORAGE_KEY: &str = "mimux.device.credential";
const UNLOCK_STORAGE_KEY: &str = "mimux.device.unlock.v1";
/// Workspace places a browser kept before it paired with a passcode, which the first lock forgets.
const WORKSPACE_STORAGE_KEYS: [&str; 2] = ["mimux.workspace.v1", "mimux.tasks.sessionChoices.v1"];
/// Longer than the app lets a page stay hidden before its unlock no longer counts.
const HIDDEN_PAST_RELOCK: Duration = Duration::from_mins(6);
/// How long pairing, unlocking, or the lock screen may take to show.
const SCREEN_WAIT_MAX: Duration = Duration::from_secs(20);
/// Bounds the wrong passcodes the check sends to reach the server's limit.
const WRONG_ATTEMPTS_MAX: usize = 8;
const SETTLE: Duration = Duration::from_millis(600);

#[tokio::main]
async fn main() -> Result<()> {
    if let Some(reason) = app::built_app_missing_reason() {
        bail!(reason);
    }
    ensure!(
        Engine::from_env()? == Engine::Chromium,
        "the check needs Chromium: the lock screen's home phone reaches the relay over WebTransport"
    );
    let started = Instant::now();
    let artifacts = match std::env::args_os().nth(1) {
        Some(directory) => PathBuf::from(directory),
        None => custom_report::workspace_root()?.join(".artifacts/device-lock-check"),
    };
    fs::create_dir_all(&artifacts)?;
    for words in [&ENGLISH, &BRAZILIAN_PORTUGUESE] {
        run(&artifacts, words).await?;
    }
    println!(
        "the passcode device locked, unlocked, relocked, and woke through the lock screen, in {:.1?}",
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
    continue_in_browser: &'static str,
    browser_name: &'static str,
    pair_browser: &'static str,
    locked: &'static str,
    passcode: &'static str,
    unlock: &'static str,
    wrong: &'static str,
    too_many: &'static str,
    wake_computer: &'static str,
    connected: &'static str,
    asleep: &'static str,
    asks_for_passcode: &'static str,
    back: &'static str,
}

const ENGLISH: Words = Words {
    suffix: "-en-light",
    browser_locale: None,
    theme: "paper",
    continue_in_browser: "Continue in browser",
    browser_name: "Browser name",
    pair_browser: "Pair browser",
    locked: "Mimux is locked",
    passcode: "Passcode",
    unlock: "Unlock",
    wrong: "That passcode isn't right.",
    too_many: "Too many wrong passcodes.",
    wake_computer: "Wake a computer",
    connected: "Connected",
    asleep: "Asleep or off",
    asks_for_passcode: "Asks for a passcode",
    back: "Back",
};

const BRAZILIAN_PORTUGUESE: Words = Words {
    suffix: "-pt-br-dark",
    browser_locale: Some("pt-BR"),
    theme: "mimux",
    continue_in_browser: "Continuar no navegador",
    browser_name: "Nome do navegador",
    pair_browser: "Parear navegador",
    locked: "O Mimux está bloqueado",
    passcode: "Código",
    unlock: "Desbloquear",
    wrong: "Esse código não está certo.",
    too_many: "Códigos errados demais.",
    wake_computer: "Acordar um computador",
    connected: "Conectado",
    asleep: "Em suspensão ou desligado",
    asks_for_passcode: "Pede um código",
    back: "Voltar",
};

/// A relay admitting the page of a server whose configuration names it, and a browser that pairs
/// with that server through a passcode-bound code.
async fn run(artifacts: &Path, words: &Words) -> Result<()> {
    let port = app::free_tcp_port()?;
    let page_origin = format!("http://127.0.0.1:{port}");
    let relay = HomePhoneRelay::start(ConnectionOrigin::parse(&page_origin)?)?;
    let server = app::start(ServerOptions {
        port: Some(port),
        config: Some(format!("wake_relay = \"{}\"\n", relay.page())),
        log_path: Some(artifacts.join(format!("device-lock-server{}.log", words.suffix))),
        ..ServerOptions::default()
    })
    .await?;
    relay_certificates_end(&server).await?;
    let session = open_browser(&page_origin, words).await?;
    let check = Check {
        server: &server,
        session: &session,
        artifacts,
        words,
    };
    let outcome = check.run().await;
    keep_failure(&session.page, artifacts, words, outcome.is_err()).await;
    session.close().await?;
    drop(relay);
    outcome
}

/// Opens a phone-sized browser in the run's language whose app starts in the run's theme and
/// keeps workspace places from before it paired, on a clock the check can move.
async fn open_browser(page_origin: &str, words: &Words) -> Result<Session> {
    let mut kept = vec![LocalStorageItem::new(THEME_STORAGE_KEY, words.theme)];
    kept.extend(
        WORKSPACE_STORAGE_KEYS
            .iter()
            .map(|key| LocalStorageItem::new(*key, "kept before pairing")),
    );
    let storage = StorageState::default().origins(vec![Origin::new(page_origin, kept)]);
    let session = browser::open_with(|options| {
        let options = options.storage_state(storage);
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
    session: &'run Session,
    artifacts: &'run Path,
    words: &'run Words,
}

impl Check<'_> {
    async fn run(&self) -> Result<()> {
        self.pair().await?;
        self.wake_while_locked().await?;
        self.unlock().await?;
        self.stay_unlocked().await?;
        self.refuse_without_unlock().await?;
        self.relock().await?;
        self.too_many_attempts().await
    }

    /// Pairs through a passcode-bound link and lands on the lock screen, with the workspace places
    /// kept before forgotten.
    async fn pair(&self) -> Result<()> {
        let page = &self.session.page;
        let grant = self
            .server
            .client()
            .await?
            .connections()
            .issue_pairing_credential(request(IssuePairingCredentialRequest {
                origin: self.server.origin(),
                passcode: Some(PASSCODE.to_owned()),
            }))
            .await?
            .into_inner();
        page.goto(&PairingGrant::try_from(grant)?.url(), None)
            .await?;
        let install = page.locator(INSTALL_BEFORE_PAIRING);
        expect(install.clone())
            .with_timeout(SCREEN_WAIT_MAX)
            .to_be_visible()
            .await
            .context("a phone opening a pairing link is first offered to install the app")?;
        self.button(self.words.continue_in_browser)
            .click(None)
            .await?;
        page.get_by_label(self.words.browser_name, true)
            .fill(BROWSER_NAME, None)
            .await?;
        self.button(self.words.pair_browser).click(None).await?;
        self.expect_locked()
            .await
            .context("a browser paired with a passcode shows the lock screen")?;
        let storage = page.local_storage();
        ensure!(
            storage.get_item(MARKER_STORAGE_KEY).await?.is_some(),
            "the app marks the device as one with a passcode"
        );
        for key in WORKSPACE_STORAGE_KEYS {
            ensure!(
                storage.get_item(key).await?.is_none(),
                "the first lock forgets {key}, a workspace place kept before pairing"
            );
        }
        self.screenshot("locked").await
    }

    /// A wrong passcode says so; the right one opens the app.
    async fn unlock(&self) -> Result<()> {
        self.enter(WRONG_PASSCODE).await?;
        self.expect_message("wrong", self.words.wrong)
            .await
            .context("a wrong passcode says so")?;
        self.screenshot("wrong-passcode").await?;
        self.enter(PASSCODE).await?;
        expect(self.session.page.locator(DEVICE_LOCK))
            .with_timeout(SCREEN_WAIT_MAX)
            .to_have_count(0)
            .await
            .context("the right passcode opens the app")?;
        self.screenshot("unlocked").await
    }

    /// A new page within the unlock's window opens the app, whose Connections the server answers
    /// only for an unlocked device.
    async fn stay_unlocked(&self) -> Result<()> {
        let page = &self.session.page;
        page.goto(&self.server.url(CONNECTIONS_PATH), None).await?;
        let device = page.locator(PAIRED_DEVICE_PASSCODE);
        expect(device.clone())
            .with_timeout(SCREEN_WAIT_MAX)
            .to_have_text(self.words.asks_for_passcode)
            .await
            .context("after a reload the app stays unlocked and lists the device's passcode")?;
        expect(page.locator(DEVICE_LOCK)).to_have_count(0).await?;
        device.scroll_into_view_if_needed().await?;
        self.screenshot("unlocked-connections").await
    }

    /// The server refuses the device's credential without the unlock and accepts it with the
    /// unlock this tab holds.
    async fn refuse_without_unlock(&self) -> Result<()> {
        let page = &self.session.page;
        let credential = page
            .local_storage()
            .get_item(CREDENTIAL_STORAGE_KEY)
            .await?
            .context("the paired app keeps a device credential")?;
        let unlock = page
            .session_storage()
            .get_item(UNLOCK_STORAGE_KEY)
            .await?
            .context("the unlocked tab keeps its unlock")?;
        let (_expires_at, token) = unlock
            .split_once(' ')
            .context("the kept unlock names its expiry and token")?;
        let client = MimuxClient::connect_authenticated(
            self.server.origin(),
            format!("Bearer {credential}").parse()?,
        )
        .await?;
        let refused = client
            .connections()
            .list_paired_devices(request(ListPairedDevicesRequest {}))
            .await
            .err()
            .map(RpcError::from)
            .context("the server answered the device's credential sent without its unlock")?;
        ensure!(
            refused.is_device_locked(),
            "the server refused the device's credential without its unlock as locked, not {refused:?}"
        );
        let mut unlocked = request(ListPairedDevicesRequest {});
        unlocked
            .metadata_mut()
            .insert(UNLOCK_HEADER, token.parse()?);
        client
            .connections()
            .list_paired_devices(unlocked)
            .await
            .context("the server accepts the device's credential with its unlock")?;
        Ok(())
    }

    /// A return after the page's wall clock moved past the hidden time the app allows locks it.
    async fn relock(&self) -> Result<()> {
        let page = &self.session.page;
        page.goto("about:blank", None).await?;
        let returned_at = SystemTime::now() + HIDDEN_PAST_RELOCK;
        self.session
            .context
            .clock()
            .set_system_time(unix_ms(returned_at)?)
            .await?;
        page.goto(&self.server.url("/"), None).await?;
        self.expect_locked()
            .await
            .context("returning after the page stayed hidden too long shows the lock screen")
    }

    /// Wake a computer shows the home phone's computers within the lock screen, from what the
    /// server's answers to the locked device taught the app.
    async fn wake_while_locked(&self) -> Result<()> {
        let page = &self.session.page;
        self.button(self.words.wake_computer).click(None).await?;
        let island = page.locator(format!("{DEVICE_LOCK} {HOME_PHONE}"));
        expect(island.clone())
            .to_be_visible()
            .await
            .context("Wake a computer shows the home phone within the lock screen")?;
        expect(island.locator(HOME_PHONE_CONNECTION))
            .with_timeout(SCREEN_WAIT_MAX)
            .to_have_text(self.words.connected)
            .await
            .context("the lock screen's home phone reaches the relay")?;
        expect(
            island
                .locator(format!(
                    "{HOME_PHONE_COMPUTER}[data-computer=\"{}\"]",
                    TOWER.name
                ))
                .locator(".home-phone-computer-tag"),
        )
        .with_timeout(SCREEN_WAIT_MAX)
        .to_have_text(self.words.asleep)
        .await
        .context("the lock screen's home phone shows tower asleep")?;
        self.screenshot("home-phone").await?;
        self.button(self.words.back).click(None).await?;
        self.expect_locked()
            .await
            .context("the home phone's back returns to the passcode")
    }

    /// Wrong passcodes past the server's limit say there were too many.
    async fn too_many_attempts(&self) -> Result<()> {
        let message = self.session.page.locator(DEVICE_LOCK_MESSAGE);
        for _ in 0..WRONG_ATTEMPTS_MAX {
            self.enter(WRONG_PASSCODE).await?;
            expect(message.clone())
                .with_timeout(SCREEN_WAIT_MAX)
                .to_be_visible()
                .await?;
            if message.get_attribute("data-message").await?.as_deref() == Some("too-many") {
                expect(message)
                    .to_contain_text(self.words.too_many)
                    .await
                    .context("too many wrong passcodes say so")?;
                return self.screenshot("too-many").await;
            }
        }
        bail!("{WRONG_ATTEMPTS_MAX} wrong passcodes never said there were too many")
    }

    async fn expect_locked(&self) -> Result<()> {
        expect(
            self.session.page.locator(DEVICE_LOCK).get_by_role(
                AriaRole::Heading,
                Some(
                    GetByRoleOptions::default()
                        .name(self.words.locked)
                        .exact(true),
                ),
            ),
        )
        .with_timeout(SCREEN_WAIT_MAX)
        .to_be_visible()
        .await?;
        Ok(())
    }

    /// Types `passcode` into the lock screen and asks it to unlock.
    async fn enter(&self, passcode: &str) -> Result<()> {
        self.session
            .page
            .get_by_label(self.words.passcode, true)
            .fill(passcode, None)
            .await?;
        self.button(self.words.unlock).click(None).await?;
        Ok(())
    }

    async fn expect_message(&self, kind: &str, text: &str) -> Result<()> {
        let message = self.session.page.locator(DEVICE_LOCK_MESSAGE);
        expect(message.clone())
            .with_timeout(SCREEN_WAIT_MAX)
            .to_have_attribute("data-message", kind)
            .await?;
        expect(message).to_have_text(text).await?;
        Ok(())
    }

    fn button(&self, name: &str) -> Locator {
        self.session.page.get_by_role(
            AriaRole::Button,
            Some(GetByRoleOptions::default().name(name).exact(true)),
        )
    }

    async fn screenshot(&self, name: &str) -> Result<()> {
        // Lets drawers and dialogs finish opening, so the picture shows them at rest.
        tokio::time::sleep(SETTLE).await;
        self.session
            .page
            .screenshot_to_file(
                &self
                    .artifacts
                    .join(format!("device-lock-{name}{}.png", self.words.suffix)),
                None,
            )
            .await?;
        Ok(())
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
            &artifacts.join(format!("device-lock-failure{suffix}.png")),
            None,
        )
        .await;
    if let Ok(tree) = page.aria_snapshot(None).await {
        let _ = fs::write(
            artifacts.join(format!("device-lock-failure{suffix}-accessibility.yaml")),
            tree,
        );
    }
}
