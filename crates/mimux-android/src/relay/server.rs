//! The relay's listener and the requests it answers.

use std::{
    net::{Ipv4Addr, SocketAddr, SocketAddrV4},
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use axum::{
    Router,
    extract::{Path, Request, State},
    http::{HeaderMap, HeaderName, HeaderValue, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse as _, Response},
    routing::{get, post},
};
use hyper::server::conn::http1;
use hyper_util::{
    rt::{TokioIo, TokioTimer},
    service::TowerToHyperService,
};
use mimux_models::{
    phone_computer_list::PhoneComputerName,
    phone_relay::{PHONE_RELAY_CERTIFICATES_PATH, PhoneRelayCertificates},
};
use mimux_wire::phone_relay::phone_relay_certificates_to_json;
use tokio::{
    net::{TcpListener, TcpStream},
    sync::{Semaphore, oneshot},
    time::MissedTickBehavior,
};
use wtransport::quinn;

use super::{
    RelaySettings, RelayStatus, WallClock,
    access::{self, AccessRefusal},
    certificate_store::RelayCertificates,
    page::{self, COMPUTERS_PATH, FONTS},
    wake_limit::WakeRequestLimit,
    web_transport::{RelayShared, SharedCertificates, WebTransportListener},
    wording::{Wording, message},
};
use crate::{
    boot_clock::BootInstant,
    language::Language,
    watch::{ComputerWatch, WakeOutcome},
};

/// How many connections the relay serves at once; it closes any more as they arrive.
const CONNECTIONS_MAX: usize = 16;
/// How long a connection may take to send a request's headers.
const HEADER_READ_TIMEOUT: Duration = Duration::from_secs(10);
/// How long the relay keeps one connection, which a browser opens again when it needs it.
const CONNECTION_LIFETIME_MAX: Duration = Duration::from_secs(120);
/// How long the relay waits after a failed accept before the next.
const ACCEPT_RETRY_DELAY: Duration = Duration::from_millis(250);
/// Nothing loads from beyond the phone, and the page's own script and style are inline.
const CONTENT_SECURITY_POLICY: &str = "default-src 'none'; style-src 'unsafe-inline'; script-src 'unsafe-inline'; font-src 'self'; connect-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";
const FONT_CACHE_CONTROL: &str = "public, max-age=604800";
/// How often the relay brings its certificates up to the wall clock between sessions, and tries
/// again to take WebTransport sessions after it could not.
const CERTIFICATE_CHECK_INTERVAL: Duration = Duration::from_mins(10);

/// Listens while the phone has an address to listen at, until `stop` fires.
pub(super) async fn run(
    watch: ComputerWatch,
    settings: RelaySettings,
    status: Arc<Mutex<RelayStatus>>,
    mut stop: oneshot::Receiver<()>,
) {
    let mut checks = tokio::time::interval(settings.address_check_interval);
    checks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let mut certificate_checks = tokio::time::interval(CERTIFICATE_CHECK_INTERVAL);
    certificate_checks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    certificate_checks.reset();
    let wake_limit = Arc::new(Mutex::new(WakeRequestLimit::default()));
    let shared = RelayShared {
        watch: watch.clone(),
        wake_limit: Arc::clone(&wake_limit),
        page_origins: settings.page_origins.clone(),
        wall_clock: settings.wall_clock.clone(),
    };
    let certificates =
        open_certificates(settings.certificate_directory.clone(), &settings.wall_clock);
    loop {
        tokio::select! {
            biased;
            _ = &mut stop => return,
            _ = checks.tick() => {}
        }
        let Some(ip) = (settings.listen_address)() else {
            report(&status, RelayStatus::NoTailnetAddress);
            continue;
        };
        let address = SocketAddrV4::new(ip, settings.port);
        let listener = match TcpListener::bind(address).await {
            Ok(listener) => listener,
            Err(error) => {
                if report(&status, RelayStatus::CannotListen { address }) {
                    log::warn!("the wake relay cannot listen at {address}: {error}");
                }
                continue;
            }
        };
        let listen = match listener.local_addr() {
            Ok(SocketAddr::V4(bound)) => bound,
            _ => address,
        };
        report(&status, RelayStatus::Listening { address: listen });
        let router = router(PageState {
            watch: watch.clone(),
            listen,
            wake_limit: Arc::clone(&wake_limit),
            certificates: certificates.clone(),
            wall_clock: settings.wall_clock.clone(),
        });
        let connections = Arc::new(Semaphore::new(CONNECTIONS_MAX));
        let mut web_transport = bind_web_transport(listen, &shared, certificates.as_ref());
        loop {
            tokio::select! {
                biased;
                _ = &mut stop => return,
                _ = checks.tick() => {
                    if let Some(web_transport) = &web_transport {
                        web_transport.sweep();
                    }
                    if !still_listening(&listener, ip, (settings.listen_address)()) {
                        report(&status, RelayStatus::Starting);
                        break;
                    }
                },
                accepted = listener.accept() => match accepted {
                    Ok((stream, _)) => serve(stream, &router, &connections),
                    Err(error) => {
                        log::debug!("the wake relay could not accept a connection: {error}");
                        tokio::time::sleep(ACCEPT_RETRY_DELAY).await;
                    }
                },
                incoming = next_session(web_transport.as_ref()) => match incoming {
                    Some(incoming) => {
                        if let Some(web_transport) = &mut web_transport {
                            web_transport.take(incoming);
                        }
                    }
                    None => {
                        log::warn!("the wake relay lost its WebTransport listener at {listen}");
                        web_transport = None;
                        certificate_checks.reset_after(settings.address_check_interval);
                    }
                },
                _ = certificate_checks.tick() => match &mut web_transport {
                    Some(web_transport) => web_transport.refresh_certificates(),
                    None => web_transport = bind_web_transport(listen, &shared, certificates.as_ref()),
                },
            }
        }
        if let Some(web_transport) = web_transport {
            web_transport.close();
        }
    }
}

fn still_listening(listener: &TcpListener, ip: Ipv4Addr, current: Option<Ipv4Addr>) -> bool {
    if current != Some(ip) {
        log::info!("the phone no longer has {ip}, so the wake relay stops listening there");
        return false;
    }
    // Android can close the listening socket while its descriptor still reports the same address.
    match rustix::net::sockopt::socket_acceptconn(listener) {
        Ok(true) => return true,
        Ok(false) => log::warn!("the wake relay lost its TCP listener on {ip}"),
        Err(error) => log::warn!("the wake relay cannot check its TCP listener on {ip}: {error}"),
    }
    false
}

/// The certificates in `directory`, or `None` without one or when it cannot be used, which leaves
/// the relay without WebTransport.
fn open_certificates(
    directory: Option<PathBuf>,
    wall_clock: &WallClock,
) -> Option<SharedCertificates> {
    let Some(directory) = directory else {
        log::warn!(
            "the wake relay has no directory for its certificates, so it takes no WebTransport sessions"
        );
        return None;
    };
    match RelayCertificates::open(directory.clone(), wall_clock.now()) {
        Ok(certificates) => Some(Arc::new(Mutex::new(certificates))),
        Err(error) => {
            log::warn!(
                "the wake relay cannot keep certificates in {}, so it takes no WebTransport sessions: {error}",
                directory.display()
            );
            None
        }
    }
}

/// The WebTransport listener at `listen`, or `None` when the relay has no certificates or cannot
/// listen there, which leaves the HTTP listener alone.
fn bind_web_transport(
    listen: SocketAddrV4,
    shared: &RelayShared,
    certificates: Option<&SharedCertificates>,
) -> Option<WebTransportListener> {
    let certificates = certificates?;
    match WebTransportListener::bind(listen, shared.clone(), Arc::clone(certificates)) {
        Ok(listener) => {
            log::info!("the wake relay takes WebTransport sessions at {listen}");
            Some(listener)
        }
        Err(error) => {
            log::warn!("the wake relay takes no WebTransport sessions at {listen}: {error}");
            None
        }
    }
}

async fn next_session(listener: Option<&WebTransportListener>) -> Option<quinn::Incoming> {
    match listener {
        Some(listener) => listener.next().await,
        None => std::future::pending().await,
    }
}

/// Sets the status, logging it when it changed; says whether it did.
fn report(status: &Mutex<RelayStatus>, next: RelayStatus) -> bool {
    let mut status = status.lock().unwrap_or_else(PoisonError::into_inner);
    if *status == next {
        return false;
    }
    *status = next;
    log::info!("wake relay: {next:?}");
    true
}

fn serve(stream: TcpStream, router: &Router, connections: &Arc<Semaphore>) {
    let Ok(permit) = Arc::clone(connections).try_acquire_owned() else {
        log::debug!("the wake relay is serving {CONNECTIONS_MAX} connections; closing another");
        return;
    };
    let service = TowerToHyperService::new(router.clone());
    tokio::spawn(async move {
        let connection = http1::Builder::new()
            .timer(TokioTimer::new())
            .header_read_timeout(HEADER_READ_TIMEOUT)
            .serve_connection(TokioIo::new(stream), service);
        if let Ok(Err(error)) = tokio::time::timeout(CONNECTION_LIFETIME_MAX, connection).await {
            log::debug!("a wake relay connection ended: {error}");
        }
        drop(permit);
    });
}

#[derive(Clone)]
struct PageState {
    watch: ComputerWatch,
    listen: SocketAddrV4,
    wake_limit: Arc<Mutex<WakeRequestLimit>>,
    certificates: Option<SharedCertificates>,
    wall_clock: WallClock,
}

impl PageState {
    fn wake_limit(&self) -> MutexGuard<'_, WakeRequestLimit> {
        self.wake_limit
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }
}

fn router(state: PageState) -> Router {
    let mut router = Router::new()
        .route("/", get(show_page))
        .route(COMPUTERS_PATH, get(show_computers))
        .route("/computers/{name}/wake", post(wake))
        .route(PHONE_RELAY_CERTIFICATES_PATH, get(show_certificates));
    for (path, font) in FONTS {
        router = router.route(
            path,
            get(move || async move {
                (
                    [
                        (header::CONTENT_TYPE, "font/otf"),
                        (header::CACHE_CONTROL, FONT_CACHE_CONTROL),
                    ],
                    font,
                )
                    .into_response()
            }),
        );
    }
    router
        .layer(middleware::from_fn_with_state(state.clone(), check_host))
        .with_state(state)
}

/// Turns away a request that names another host, and gives every answer the page's headers.
async fn check_host(State(state): State<PageState>, request: Request, next: Next) -> Response {
    let host = header_text(request.headers(), &header::HOST);
    let mut response = match access::check_host(host, state.listen) {
        Ok(()) => next.run(request).await,
        Err(refusal) => refused(wording(request.headers()), refusal),
    };
    let headers = response.headers_mut();
    for (name, value) in [
        (
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(CONTENT_SECURITY_POLICY),
        ),
        (
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        ),
        (
            header::REFERRER_POLICY,
            HeaderValue::from_static("no-referrer"),
        ),
        (header::VARY, HeaderValue::from_static("Accept-Language")),
    ] {
        headers.insert(name, value);
    }
    if !headers.contains_key(header::CACHE_CONTROL) {
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    response
}

async fn show_page(State(state): State<PageState>, headers: HeaderMap) -> Response {
    let home = state.watch.read(BootInstant::now());
    html(page::page(&home, wording(&headers)))
}

async fn show_computers(State(state): State<PageState>, headers: HeaderMap) -> Response {
    let home = state.watch.read(BootInstant::now());
    html(page::computers(&home, wording(&headers)))
}

/// Lists the WebTransport listener's certificates and its address, for the servers that hand them
/// to the app's pages; 404 while the relay has none.
async fn show_certificates(State(state): State<PageState>) -> Response {
    let Some(certificates) = &state.certificates else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let listed = PhoneRelayCertificates {
        listen: state.listen,
        certificates: certificates
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .published(state.wall_clock.now()),
    };
    match phone_relay_certificates_to_json(&listed) {
        Ok(json) => ([(header::CONTENT_TYPE, "application/json")], json).into_response(),
        Err(error) => {
            log::warn!("the wake relay cannot list its certificates: {error}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// Wakes the computer named in the path: 202 once its packets are on their way, and a sentence
/// the page shows otherwise.
async fn wake(
    State(state): State<PageState>,
    Path(name): Path<String>,
    headers: HeaderMap,
) -> Response {
    let wording = wording(&headers);
    if let Err(refusal) = access::check_wake_origin(
        header_text(&headers, &header::HOST),
        header_text(&headers, &header::ORIGIN),
    ) {
        return refused(wording, refusal);
    }
    if let Err(wait) = state.wake_limit().take(BootInstant::now()) {
        let seconds = wait.as_secs().max(1).to_string();
        let mut response = text(
            StatusCode::TOO_MANY_REQUESTS,
            wording.say(message::WAKE_TOO_MANY, &[&seconds]),
        );
        if let Ok(value) = HeaderValue::from_str(&seconds) {
            response.headers_mut().insert(header::RETRY_AFTER, value);
        }
        return response;
    }
    let Some(computer) = PhoneComputerName::new(&name) else {
        return text(
            StatusCode::NOT_FOUND,
            wording.say(message::WAKE_NO_SUCH_COMPUTER, &[&name]),
        );
    };
    match state.watch.request_wake(&computer, BootInstant::now()) {
        WakeOutcome::Sending => StatusCode::ACCEPTED.into_response(),
        WakeOutcome::Refused => text(
            StatusCode::CONFLICT,
            wording.say(message::WAKE_REFUSED, &[]),
        ),
        WakeOutcome::NotAsleep => text(
            StatusCode::CONFLICT,
            wording.say(message::WAKE_NOT_ASLEEP, &[computer.as_str()]),
        ),
        WakeOutcome::NoSuchComputer => text(
            StatusCode::NOT_FOUND,
            wording.say(message::WAKE_NO_SUCH_COMPUTER, &[computer.as_str()]),
        ),
    }
}

fn refused(wording: Wording, refusal: AccessRefusal) -> Response {
    let sentence = match refusal {
        AccessRefusal::Host => message::FOREIGN_HOST,
        AccessRefusal::Origin => message::WAKE_FOREIGN_ORIGIN,
    };
    text(StatusCode::FORBIDDEN, wording.say(sentence, &[]))
}

fn wording(headers: &HeaderMap) -> Wording {
    Wording::new(Language::from_accept_language(header_text(
        headers,
        &header::ACCEPT_LANGUAGE,
    )))
}

fn header_text<'headers>(headers: &'headers HeaderMap, name: &HeaderName) -> Option<&'headers str> {
    headers.get(name).and_then(|value| value.to_str().ok())
}

fn html(body: String) -> Response {
    ([(header::CONTENT_TYPE, "text/html; charset=utf-8")], body).into_response()
}

fn text(status: StatusCode, body: String) -> Response {
    (
        status,
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        body,
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::{Ipv4Addr, TcpListener, still_listening};

    #[tokio::test]
    async fn a_closed_listener_needs_rebinding_even_if_the_address_is_unchanged() {
        let ip = Ipv4Addr::LOCALHOST;
        let listener = TcpListener::bind((ip, 0)).await.unwrap();
        assert!(still_listening(&listener, ip, Some(ip)));

        rustix::net::shutdown(&listener, rustix::net::Shutdown::Both).unwrap();
        assert_eq!(listener.local_addr().unwrap().ip(), ip);
        assert!(!still_listening(&listener, ip, Some(ip)));
    }
}
