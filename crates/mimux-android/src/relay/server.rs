//! The relay's listener and the requests it answers.

use std::{
    net::{SocketAddr, SocketAddrV4},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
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
use mimux_models::phone_computer_list::PhoneComputerName;
use tokio::{
    net::{TcpListener, TcpStream},
    sync::{Semaphore, oneshot},
    time::MissedTickBehavior,
};

use super::{
    RelaySettings, RelayStatus,
    access::{self, AccessRefusal},
    page::{self, COMPUTERS_PATH, FONTS},
    wake_limit::WakeRequestLimit,
    wording::{Wording, message},
};
use crate::{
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

/// Listens while the phone has an address to listen at, until `stop` fires.
pub(super) async fn run(
    watch: ComputerWatch,
    settings: RelaySettings,
    status: Arc<Mutex<RelayStatus>>,
    mut stop: oneshot::Receiver<()>,
) {
    let mut checks = tokio::time::interval(settings.address_check_interval);
    checks.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let wake_limit = Arc::new(Mutex::new(WakeRequestLimit::default()));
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
        });
        let connections = Arc::new(Semaphore::new(CONNECTIONS_MAX));
        loop {
            tokio::select! {
                biased;
                _ = &mut stop => return,
                accepted = listener.accept() => match accepted {
                    Ok((stream, _)) => serve(stream, &router, &connections),
                    Err(error) => {
                        log::debug!("the wake relay could not accept a connection: {error}");
                        tokio::time::sleep(ACCEPT_RETRY_DELAY).await;
                    }
                },
                _ = checks.tick() => {
                    if (settings.listen_address)() != Some(ip) {
                        log::info!("the phone no longer has {ip}, so the wake relay stops listening there");
                        break;
                    }
                }
            }
        }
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
        .route("/computers/{name}/wake", post(wake));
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
    let home = state.watch.read(Instant::now());
    html(page::page(&home, wording(&headers)))
}

async fn show_computers(State(state): State<PageState>, headers: HeaderMap) -> Response {
    let home = state.watch.read(Instant::now());
    html(page::computers(&home, wording(&headers)))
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
    if let Err(wait) = state.wake_limit().take(Instant::now()) {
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
    match state.watch.request_wake(&computer, Instant::now()) {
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
