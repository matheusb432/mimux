//! Checks, in headless Chromium at phone size, how an app that holds only its pairing cookie
//! obtains a device credential of its own: three windows that open terminals together end on one
//! credential and keep their terminals; a credential another computer issued is adopted when the
//! page's box accepts it and replaced when only the cookie answers for it; a window whose streams
//! opened on the cookie keeps them while another obtains the credential, and one that calls another
//! computer with that computer's credential keeps no pairing; a window that hangs or
//! dies while it obtains the credential holds another's terminal no longer than the app's own
//! bound; and with full or refused storage, launches leave the cookie's pairing as it is and open a
//! terminal on it.
//!
//! Each journey has its own isolated server, since a server admits few pairings a minute, and its
//! own browser. `just e2e-device-credential` builds the debug application and runs it; a failure
//! leaves its windows' screenshots and each server's log under
//! `.artifacts/device-credential-check/`.

use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result, bail, ensure};
use mimux_benchmarks::custom_report;
use mimux_browser_benchmarks::{
    app::{self, ProfileFileFilterSeed, ServerOptions, ServerProcess, TrackedProjectSeed},
    browser::{self, Engine, Session},
    handles, terminal,
};
use mimux_client::{MimuxClient, request};
use mimux_wire::pb;
use playwright_rs::protocol::Page;

const SESSION: &str = "credential";
const WINDOWS: usize = 3;
const PAIRING_CHECK: &str = "**/mimux.v1.ConnectionService/GetConnectionAuthentication";
/// A call the app makes while it obtains its credential, before it pairs, that changes nothing when
/// the browser lets it go with its closing window.
const OBTAINING: &str = "**/mimux.v1.ConnectionService/ListPairedDevices";
/// Bounds how long a terminal may wait for the credential, past the app's own bound on holding it.
const HOLD_WAIT: Duration = Duration::from_secs(15);
/// How often the windows open together, since how their swaps interleave varies.
const WINDOWS_ROUNDS: usize = 6;
const LAUNCHES: usize = 3;
const DEVICE_LABEL: &str = "Benchmark browser";
const CREDENTIAL_STORAGE_KEY: &str = "mimux.device.credential";
const LEGACY_CREDENTIALS_STORAGE_KEY: &str = "mimux.computer.credentials";
const BOXES_STORAGE_KEY: &str = "mimux.boxes.v1";
const GATEWAY_STORAGE_KEY: &str = "mimux.gateway";
/// Another computer, which answers nothing.
const OTHER_COMPUTER: &str = "https://other.example.ts.net";
/// Bounds the wait for the app to obtain its credential.
const CREDENTIAL_WAIT: Duration = Duration::from_secs(30);
/// How long the paired devices stay unchanged once no window is about to change them.
const SETTLED: Duration = Duration::from_secs(3);
/// Longer than a window waits for others' streams to leave the cookie before it revokes its
/// pairing.
const REVOCATION_WATCH: Duration = Duration::from_secs(13);
/// Refuses every use of the page's local storage, as a browser set to block it does, which
/// Playwright cannot set without also blocking the cookie.
const REFUSE_STORAGE: &str = "Object.defineProperty(window, 'localStorage', { get() { throw new DOMException('refused', 'SecurityError'); } });";
/// Fills the origin's local storage to its last character.
const FILL_STORAGE: &str = "() => { let text = 'x'.repeat(4 * 1024 * 1024); let index = 0; \
     while (text.length > 0) { \
       try { localStorage.setItem('filler' + index, text); index += 1; } \
       catch { text = text.slice(text.length / 2 + 1); } } \
     return index; }";

#[tokio::main]
async fn main() -> Result<()> {
    if let Some(reason) = app::built_app_missing_reason() {
        bail!(reason);
    }
    ensure!(
        Engine::from_env()? == Engine::Chromium,
        "the check needs Chromium: terminals stream over WebTransport"
    );
    let artifacts = custom_report::workspace_root()?.join(".artifacts/device-credential-check");
    if artifacts.exists() {
        fs::remove_dir_all(&artifacts)?;
    }
    fs::create_dir_all(&artifacts)?;

    let mut failures = Vec::new();
    for journey in Journey::all() {
        match run(journey, &artifacts).await {
            Ok(()) => println!("{}: passed", journey.name()),
            Err(error) => {
                println!("{}: {error:#}", journey.name());
                failures.push(journey.name());
            }
        }
    }
    ensure!(failures.is_empty(), "failed: {}", failures.join(", "));
    Ok(())
}

#[derive(Clone, Copy, Debug)]
enum Journey {
    Windows(usize),
    LegacyCredentialRejected,
    LegacyCredentialAccepted,
    WindowOnCookie,
    WindowElsewhere,
    WindowHangs,
    WindowDies,
    StorageFull,
    StorageRefused,
}

impl Journey {
    fn all() -> impl Iterator<Item = Self> {
        (1..=WINDOWS_ROUNDS).map(Self::Windows).chain([
            Self::LegacyCredentialRejected,
            Self::LegacyCredentialAccepted,
            Self::WindowOnCookie,
            Self::WindowElsewhere,
            Self::WindowHangs,
            Self::WindowDies,
            Self::StorageFull,
            Self::StorageRefused,
        ])
    }

    const fn service_workers(self) -> &'static str {
        match self {
            Self::WindowOnCookie | Self::WindowElsewhere | Self::WindowHangs | Self::WindowDies => {
                "block"
            }
            _ => "allow",
        }
    }

    fn name(self) -> String {
        match self {
            Self::Windows(round) => format!("windows-{round}"),
            Self::LegacyCredentialRejected => "legacy-credential-rejected".to_owned(),
            Self::LegacyCredentialAccepted => "legacy-credential-accepted".to_owned(),
            Self::WindowOnCookie => "window-on-cookie".to_owned(),
            Self::WindowElsewhere => "window-elsewhere".to_owned(),
            Self::WindowHangs => "window-hangs".to_owned(),
            Self::WindowDies => "window-dies".to_owned(),
            Self::StorageFull => "storage-full".to_owned(),
            Self::StorageRefused => "storage-refused".to_owned(),
        }
    }
}

async fn run(journey: Journey, artifacts: &Path) -> Result<()> {
    let workspace = tempfile::tempdir()?;
    let mut options = server_options(workspace.path())?;
    options.log_path = Some(artifacts.join(format!("{}-server.log", journey.name())));
    let server = app::start(options).await?;
    let session = browser::open_with(|options| {
        // Routes see a page's requests only while no service worker forwards them, and the
        // worker's work at a launch makes windows that open together meet more often.
        options.service_workers(journey.service_workers().to_owned())
    })
    .await?;
    let outcome = match journey {
        Journey::Windows(_) => open_windows_together(&server, &session).await,
        Journey::LegacyCredentialRejected => replace_a_rejected_credential(&server, &session).await,
        Journey::LegacyCredentialAccepted => adopt_an_accepted_credential(&server, &session).await,
        Journey::WindowOnCookie => open_beside_a_window_on_the_cookie(&server, &session).await,
        Journey::WindowElsewhere => open_beside_a_window_elsewhere(&server, &session).await,
        Journey::WindowHangs => open_beside_a_hung_window(&server, &session).await,
        Journey::WindowDies => open_beside_a_dying_window(&server, &session).await,
        Journey::StorageFull => launch_with_full_storage(&server, &session).await,
        Journey::StorageRefused => launch_with_refused_storage(&server, &session).await,
    };
    if outcome.is_err() {
        for (index, page) in session.context.pages().iter().enumerate() {
            let failure = failure_path(artifacts, journey, index);
            let _ = page.screenshot_to_file(&failure, None).await;
        }
    }
    let closed = session.close().await;
    outcome?;
    closed
}

fn failure_path(artifacts: &Path, journey: Journey, index: usize) -> PathBuf {
    artifacts.join(format!("{}-failure-{index}.png", journey.name()))
}

/// One project whose session echoes what it receives.
fn server_options(workspace: &Path) -> Result<ServerOptions> {
    let project = workspace.join(SESSION);
    fs::create_dir(&project)?;
    ServerOptions::tracked_profile(
        "Credential",
        vec![TrackedProjectSeed::new(project, "CRD", SESSION, SESSION)],
        ProfileFileFilterSeed::ProfileProjects,
    )
}

async fn open_windows_together(server: &ServerProcess, session: &Session) -> Result<()> {
    server.authorize(&session.page).await?;
    let client = server.client().await?;
    let cookie_devices = paired_devices(&client).await?;
    let mut windows = vec![session.page.clone()];
    while windows.len() < WINDOWS {
        windows.push(session.context.new_page().await?);
    }

    let mut opening = tokio::task::JoinSet::new();
    for window in windows.clone() {
        let url = server.url(&format!("/terminal?term={SESSION}"));
        opening.spawn(async move { window.goto(&url, None).await.map(|_| ()) });
    }
    for opened in opening.join_all().await {
        opened?;
    }
    wait_for_credential(&session.page).await?;
    let devices = settled_devices(&client).await?;

    let mut lost = Vec::new();
    for (index, window) in windows.iter().enumerate() {
        let keys = format!("window{index}");
        if let Err(error) = type_into_terminal(window, &keys).await {
            lost.push(format!("window {index}: {error:#}"));
        }
    }
    ensure!(lost.is_empty(), "lost terminals: {}", lost.join("; "));
    ensure!(
        devices.len() == 1 && !cookie_devices.contains(&devices[0]),
        "{} devices remain paired, of which {} by the cookie: one new one was expected",
        devices.len(),
        devices
            .iter()
            .filter(|device| cookie_devices.contains(device))
            .count()
    );
    Ok(())
}

/// A window's terminal opens on the cookie while its pairing checks fail; another window then
/// obtains the credential and leaves the cookie's pairing, which carries that terminal, alone.
async fn open_beside_a_window_on_the_cookie(
    server: &ServerProcess,
    session: &Session,
) -> Result<()> {
    let on_cookie = &session.page;
    server.authorize(on_cookie).await?;
    let client = server.client().await?;
    let cookie_devices = paired_devices(&client).await?;
    on_cookie
        .route(
            PAIRING_CHECK,
            |route| async move { route.abort(None).await },
        )
        .await?;
    open_terminal(on_cookie, server).await?;
    expect_attached(on_cookie).await?;
    type_into_terminal(on_cookie, "cookie").await?;

    let obtaining = session.context.new_page().await?;
    open_terminal(&obtaining, server).await?;
    wait_for_credential(&obtaining).await?;
    type_into_terminal(&obtaining, "obtained").await?;
    tokio::time::sleep(REVOCATION_WATCH).await;
    let devices = paired_devices(&client).await?;
    ensure!(
        devices.len() == 2 && cookie_devices.iter().all(|device| devices.contains(device)),
        "the pairing that carries another window's streams did not stay beside the new one"
    );
    type_into_terminal(on_cookie, "still attached").await
}

/// A window that calls another computer with that computer's credential has no stream on the
/// cookie, whose pairing another window's credential replaces.
async fn open_beside_a_window_elsewhere(server: &ServerProcess, session: &Session) -> Result<()> {
    let elsewhere = &session.page;
    server.authorize(elsewhere).await?;
    let client = server.client().await?;
    let cookie_devices = paired_devices(&client).await?;
    elsewhere
        .route(
            PAIRING_CHECK,
            |route| async move { route.abort(None).await },
        )
        .await?;
    let (called, mut calls) = tokio::sync::watch::channel(false);
    elsewhere
        .route(&format!("{OTHER_COMPUTER}/**"), move |route| {
            called.send_replace(true);
            async move { route.abort(None).await }
        })
        .await?;
    keep_legacy_credential(elsewhere, server, &"a".repeat(64)).await?;
    let boxes = format!(
        "{} {}\n{OTHER_COMPUTER} other",
        server.origin(),
        app::MACHINE_NAME
    );
    write_storage(elsewhere, BOXES_STORAGE_KEY, &boxes).await?;
    write_storage(elsewhere, GATEWAY_STORAGE_KEY, OTHER_COMPUTER).await?;
    open_terminal(elsewhere, server).await?;
    tokio::time::timeout(CREDENTIAL_WAIT, calls.wait_for(|called| *called))
        .await
        .context("the window did not call the other computer")??;

    let obtaining = session.context.new_page().await?;
    open_bare_page(&obtaining, server).await?;
    write_storage(&obtaining, GATEWAY_STORAGE_KEY, &server.origin()).await?;
    open_terminal(&obtaining, server).await?;
    wait_for_credential(&obtaining).await?;
    type_into_terminal(&obtaining, "obtained").await?;
    let devices = settled_devices(&client).await?;
    ensure!(
        devices.len() == 1 && devices != cookie_devices,
        "the cookie's pairing was not replaced, with {} devices paired",
        devices.len()
    );
    Ok(())
}

/// A window that never finishes obtaining the credential holds another's terminal no longer than
/// the app bounds it; once the first closed, the other's next launch obtains the credential.
async fn open_beside_a_hung_window(server: &ServerProcess, session: &Session) -> Result<()> {
    server.authorize(&session.page).await?;
    let hung = open_hung_window(server, session).await?;
    let window = &session.page;
    open_terminal(window, server).await?;
    expect_attached(window).await?;
    type_into_terminal(window, "cookie").await?;
    hung.close().await?;
    open_terminal(window, server).await?;
    wait_for_credential(window).await?;
    type_into_terminal(window, "obtained").await
}

/// A window that closes while it obtains the credential leaves obtaining it to one that waits.
async fn open_beside_a_dying_window(server: &ServerProcess, session: &Session) -> Result<()> {
    server.authorize(&session.page).await?;
    let client = server.client().await?;
    let cookie_devices = paired_devices(&client).await?;
    let hung = open_hung_window(server, session).await?;
    let window = &session.page;
    open_terminal(window, server).await?;
    tokio::time::sleep(Duration::from_secs(2)).await;
    hung.close().await?;
    wait_for_credential(window).await?;
    type_into_terminal(window, "obtained").await?;
    let devices = settled_devices(&client).await?;
    ensure!(
        devices.len() == 1 && devices != cookie_devices,
        "the waiting window did not replace the cookie's pairing"
    );
    Ok(())
}

/// Opens a window that never finishes obtaining the credential, and waits until it started.
async fn open_hung_window(server: &ServerProcess, session: &Session) -> Result<Page> {
    let (called, mut calls) = tokio::sync::watch::channel(false);
    let hung = session.context.new_page().await?;
    hung.route(OBTAINING, move |_| {
        called.send_replace(true);
        std::future::ready(Ok(()))
    })
    .await?;
    open_terminal(&hung, server).await?;
    tokio::time::timeout(CREDENTIAL_WAIT, calls.wait_for(|called| *called))
        .await
        .context("the window did not start to obtain the credential")??;
    Ok(hung)
}

async fn open_terminal(page: &Page, server: &ServerProcess) -> Result<()> {
    page.goto(&server.url(&format!("/terminal?term={SESSION}")), None)
        .await?;
    Ok(())
}

/// Waits until the terminal left connecting.
async fn expect_attached(page: &Page) -> Result<()> {
    let connecting = page.locator(".terminal-connection-progress");
    playwright_rs::expect(page.locator(handles::TERM_HOST))
        .to_be_visible()
        .await?;
    playwright_rs::expect(connecting)
        .with_timeout(HOLD_WAIT)
        .to_be_hidden()
        .await?;
    Ok(())
}

async fn replace_a_rejected_credential(server: &ServerProcess, session: &Session) -> Result<()> {
    let page = &session.page;
    server.authorize(page).await?;
    let client = server.client().await?;
    let cookie_devices = paired_devices(&client).await?;
    let rejected = "a".repeat(64);
    keep_legacy_credential(page, server, &rejected).await?;
    open_terminal(page, server).await?;
    let kept = wait_for_credential(page).await?;
    ensure!(
        kept != rejected,
        "the app kept a credential the page's box rejects"
    );
    let devices = settled_devices(&client).await?;
    ensure!(
        devices.len() == 1 && devices != cookie_devices,
        "the app did not replace its cookie's pairing"
    );
    type_into_terminal(page, "replaced").await
}

async fn adopt_an_accepted_credential(server: &ServerProcess, session: &Session) -> Result<()> {
    let page = &session.page;
    server.authorize(page).await?;
    let client = server.client().await?;
    let accepted = pair_for_credential(server, &client).await?;
    let devices = paired_devices(&client).await?;
    keep_legacy_credential(page, server, &accepted).await?;
    open_terminal(page, server).await?;
    ensure!(
        wait_for_credential(page).await? == accepted,
        "the app did not adopt a credential the page's box accepts"
    );
    ensure!(
        settled_devices(&client).await? == devices,
        "the app paired again although it held an accepted credential"
    );
    type_into_terminal(page, "adopted").await
}

async fn launch_with_full_storage(server: &ServerProcess, session: &Session) -> Result<()> {
    server.authorize(&session.page).await?;
    open_bare_page(&session.page, server).await?;
    let written = session.page.evaluate::<(), u32>(FILL_STORAGE, None).await?;
    ensure!(written > 0, "the check filled no storage");
    launch_on_the_cookie(server, &session.page).await
}

async fn launch_with_refused_storage(server: &ServerProcess, session: &Session) -> Result<()> {
    server.authorize(&session.page).await?;
    session.page.add_init_script(REFUSE_STORAGE).await?;
    launch_on_the_cookie(server, &session.page).await
}

/// Launches the app repeatedly, each time onto a terminal, and expects no pairing of its own.
async fn launch_on_the_cookie(server: &ServerProcess, page: &Page) -> Result<()> {
    let client = server.client().await?;
    let cookie_devices = paired_devices(&client).await?;
    for launch in 0..LAUNCHES {
        open_terminal(page, server).await?;
        type_into_terminal(page, &format!("launch{launch}"))
            .await
            .with_context(|| format!("launch {launch}"))?;
        let devices = settled_devices(&client).await?;
        ensure!(
            devices == cookie_devices,
            "launch {launch} left {} paired devices",
            devices.len()
        );
    }
    Ok(())
}

/// Opens a page of the server's origin that does not start the app.
async fn open_bare_page(page: &Page, server: &ServerProcess) -> Result<()> {
    page.goto(&server.url("/manifest.webmanifest"), None)
        .await?;
    Ok(())
}

/// Keeps `credential` as another computer's, before the app first starts.
async fn keep_legacy_credential(
    page: &Page,
    server: &ServerProcess,
    credential: &str,
) -> Result<()> {
    open_bare_page(page, server).await?;
    write_storage(
        page,
        LEGACY_CREDENTIALS_STORAGE_KEY,
        &format!("{OTHER_COMPUTER} {credential}"),
    )
    .await
}

/// Writes the origin's storage before the app reads it.
async fn write_storage(page: &Page, key: &str, value: &str) -> Result<()> {
    // Playwright binds no storage writes of a context that is already open.
    page.evaluate::<_, bool>(
        "([key, value]) => { localStorage.setItem(key, value); return true; }",
        Some(&[key, value]),
    )
    .await?;
    Ok(())
}

/// Pairs one more device with the server, as a computer the app was paired with earlier does.
async fn pair_for_credential(server: &ServerProcess, client: &MimuxClient) -> Result<String> {
    let grant = client
        .connections()
        .issue_pairing_credential(request(pb::IssuePairingCredentialRequest {
            origin: server.origin(),
            passcode: None,
        }))
        .await?
        .into_inner();
    let mut exchange = request(pb::PairDeviceRequest {
        credential: grant.credential,
        label: DEVICE_LABEL.to_owned(),
        credential_in_response: true,
    });
    exchange
        .metadata_mut()
        .insert("origin", server.origin().parse()?);
    Ok(MimuxClient::connect(server.origin())
        .await?
        .connections()
        .pair_device(exchange)
        .await?
        .into_inner()
        .device_credential)
}

async fn wait_for_credential(page: &Page) -> Result<String> {
    let deadline = Instant::now() + CREDENTIAL_WAIT;
    loop {
        let kept = page
            .evaluate::<_, Option<String>>(
                "key => localStorage.getItem(key)",
                Some(&CREDENTIAL_STORAGE_KEY),
            )
            .await?;
        if let Some(kept) = kept {
            return Ok(kept);
        }
        ensure!(
            Instant::now() < deadline,
            "the app kept no device credential within {CREDENTIAL_WAIT:?}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// The paired devices once they stayed the same for a while.
async fn settled_devices(client: &MimuxClient) -> Result<Vec<String>> {
    let deadline = Instant::now() + CREDENTIAL_WAIT;
    let mut devices = paired_devices(client).await?;
    let mut settled_at = Instant::now() + SETTLED;
    while Instant::now() < settled_at {
        ensure!(
            Instant::now() < deadline,
            "the paired devices kept changing for {CREDENTIAL_WAIT:?}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
        let current = paired_devices(client).await?;
        if current != devices {
            devices = current;
            settled_at = Instant::now() + SETTLED;
        }
    }
    Ok(devices)
}

async fn paired_devices(client: &MimuxClient) -> Result<Vec<String>> {
    let mut devices: Vec<String> = client
        .connections()
        .list_paired_devices(request(pb::ListPairedDevicesRequest {}))
        .await?
        .into_inner()
        .devices
        .into_iter()
        .map(|device| device.device_id)
        .collect();
    devices.sort();
    Ok(devices)
}

async fn type_into_terminal(page: &Page, keys: &str) -> Result<()> {
    let host = page.locator(handles::TERM_HOST);
    playwright_rs::expect(host.clone()).to_be_visible().await?;
    host.evaluate::<bool, _>(
        "(host, keys) => { host.__mimuxTerminal.input(keys); return true; }",
        Some(keys),
    )
    .await?;
    terminal::expect_output_contains(page, keys).await
}
