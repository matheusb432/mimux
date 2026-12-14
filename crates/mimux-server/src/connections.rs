use std::{collections::HashMap, sync::Arc, time::Instant};

use axum::{
    extract::{Request, State},
    http::{Method, StatusCode, header},
    middleware::Next,
    response::Response,
};
use mimux_application::connections::{
    ConnectionError, DevicePasscodeState,
    authenticate::{self, AuthenticatedPairedDevice},
    clear_device_passcode::{self, ClearDevicePasscode},
    revoke_device,
    set_device_passcode::{self, SetDevicePasscode},
};
use mimux_infra::connections::{credential_hash, verify_unlock_token};
use mimux_models::{
    connections::{
        AuthenticatedDevice, ConnectionCredential, ConnectionOrigin, PairedDeviceId,
        device_lock::UnlockToken,
    },
    workspace::PairedDevicePasscodeSecretsValue,
};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

pub(crate) mod app_grants;
pub(crate) mod file_previews;
mod lan_hosts;
pub(crate) mod loopback_hosts;
pub(crate) mod pairing_attempts;
pub(crate) mod refusal_log;
pub(crate) mod unlock_attempts;

/// The most characters of a request's authority a log line keeps: a whole host name with its port.
const AUTHORITY_LOGGED_CHARS_MAX: usize = 260;

/// The longest an unlocked access outlives its unlock token by the wall clock, which keeps
/// counting while this box sleeps, unlike its timers.
const UNLOCK_EXPIRY_CHECK_INTERVAL: std::time::Duration = std::time::Duration::from_secs(30);

#[derive(Clone)]
pub(crate) struct ConnectionSecurity {
    host_hash: [u8; 32],
    admission: Arc<tokio::sync::Semaphore>,
    pub(crate) database: sqlx::SqlitePool,
    pub(crate) local_origin: ConnectionOrigin,
    tailscale: mimux_infra::connections::tailscale::TailscaleCli,
    loopback_hosts: Arc<loopback_hosts::LoopbackHosts>,
    devices: Arc<Mutex<HashMap<PairedDeviceId, CancellationToken>>>,
    pairing_attempts: Arc<Mutex<pairing_attempts::PairingAttempts>>,
    pub(crate) unlock_attempts: Arc<unlock_attempts::UnlockAttempts>,
    previews: Arc<Mutex<file_previews::FilePreviewGrants>>,
    apps: Arc<Mutex<app_grants::AppGrants>>,
    app_grant_refusal_log: Arc<Mutex<refusal_log::RefusalLog>>,
    pub(crate) pairing_changes: tokio::sync::watch::Sender<()>,
    pub(crate) pairing_watchers: Arc<tokio::sync::Semaphore>,
}

#[derive(Clone)]
pub(crate) struct ConnectionAccess {
    pub(crate) device: Option<AuthenticatedDevice>,
    pub(crate) lock: AccessLock,
    pub(crate) cancellation: ConnectionCancellation,
}

impl ConnectionAccess {
    /// This computer's own access, which no device revocation ends.
    pub(crate) fn host() -> Self {
        Self {
            device: None,
            lock: AccessLock::NotRequired { cleared_at: None },
            cancellation: ConnectionCancellation::default(),
        }
    }
}

/// Whether a passcode guards an access, as its request proved.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum AccessLock {
    /// No passcode guards it: this computer's own access, or a device this box holds no passcode
    /// for, with when its passcode was last cleared here.
    NotRequired { cleared_at: Option<jiff::Timestamp> },
    /// The device's passcode guards it, and the request carried an unlock token for it, whose
    /// expiry ends the access.
    Unlocked,
    /// The device's passcode guards it, and the request carried no unlock token this box accepts,
    /// so it reaches only [`LOCKED_RPC_PATHS`].
    Locked,
}

#[derive(Clone, Default)]
pub(crate) struct ConnectionCancellation {
    device: CancellationToken,
    /// When the unlock token that admitted the access stops unlocking its device.
    unlock_expires_at: Option<jiff::Timestamp>,
    pub(crate) listener: CancellationToken,
}

impl ConnectionCancellation {
    pub(crate) fn is_cancelled(&self) -> bool {
        self.device.is_cancelled()
            || self.listener.is_cancelled()
            || self
                .unlock_expires_at
                .is_some_and(|expires_at| jiff::Timestamp::now() >= expires_at)
    }

    pub(crate) async fn cancelled(&self) {
        tokio::select! {
            () = self.device.cancelled() => {},
            () = self.listener.cancelled() => {},
            () = unlock_expiry(self.unlock_expires_at) => {},
        }
    }
}

/// Waits until `expires_at` by the wall clock, or forever without it.
async fn unlock_expiry(expires_at: Option<jiff::Timestamp>) {
    let Some(expires_at) = expires_at else {
        return std::future::pending().await;
    };
    loop {
        let remaining = jiff::Timestamp::now().duration_until(expires_at);
        if !remaining.is_positive() {
            return;
        }
        tokio::time::sleep(remaining.unsigned_abs().min(UNLOCK_EXPIRY_CHECK_INTERVAL)).await;
    }
}

#[derive(Clone)]
pub(crate) struct ListenerCancellation(pub(crate) CancellationToken);

/// The calling page and this server as that page reached it, which differ when one installed
/// client calls several computers.
#[derive(Clone)]
pub(crate) struct ConnectionRequestOrigin {
    /// Browser device credentials are bound to this origin.
    pub(crate) page: ConnectionOrigin,
    /// The page's scheme with the requested authority.
    pub(crate) server: ConnectionOrigin,
}

impl ConnectionRequestOrigin {
    /// Accepts a page only on the server's site, where browsers send its `SameSite` credential.
    fn from_page(page: ConnectionOrigin, authority: &str) -> Option<Self> {
        let server = page.with_authority(authority).ok()?;
        (site(&page) == site(&server)).then_some(Self { page, server })
    }

    /// A request from a page this server served at `origin`, such as one without `Origin`.
    pub(crate) fn served_here(origin: &ConnectionOrigin) -> Self {
        Self {
            page: origin.clone(),
            server: origin.clone(),
        }
    }

    /// The calling page when another computer served it, which must be allowed to embed the
    /// frames it mounts here.
    pub(crate) fn foreign_page(&self) -> Option<&ConnectionOrigin> {
        (self.page != self.server).then_some(&self.page)
    }
}

/// The registrable domain that browsers compare for `SameSite` cookies, or the whole host when it
/// has none, such as an IP address.
fn site(origin: &ConnectionOrigin) -> &str {
    origin
        .domain()
        .and_then(psl::domain_str)
        .unwrap_or_else(|| origin.host())
}

fn request_authority<'a>(
    uri: &'a axum::http::Uri,
    headers: &'a axum::http::HeaderMap,
) -> Option<&'a str> {
    uri.authority()
        .map(axum::http::uri::Authority::as_str)
        .or_else(|| {
            headers
                .get(header::HOST)
                .and_then(|value| value.to_str().ok())
        })
}

impl ConnectionSecurity {
    pub(crate) fn new(
        credential: &ConnectionCredential,
        database: sqlx::SqlitePool,
        local_origin: ConnectionOrigin,
        tailscale: mimux_infra::connections::tailscale::TailscaleCli,
    ) -> Self {
        Self {
            host_hash: credential_hash(credential),
            admission: Arc::new(tokio::sync::Semaphore::new(16)),
            database,
            local_origin,
            tailscale,
            loopback_hosts: Arc::default(),
            devices: Arc::default(),
            pairing_attempts: Arc::default(),
            unlock_attempts: Arc::default(),
            previews: Arc::default(),
            apps: Arc::default(),
            app_grant_refusal_log: Arc::default(),
            pairing_changes: tokio::sync::watch::channel(()).0,
            pairing_watchers: Arc::new(tokio::sync::Semaphore::new(8)),
        }
    }

    pub(crate) async fn issue_file_preview(
        &self,
        scope: mimux_application::files::open_file_preview::FilePreviewScope,
        origin: &ConnectionRequestOrigin,
        connection: ConnectionAccess,
    ) -> anyhow::Result<String> {
        let credential = mimux_infra::connections::generate_credential()?;
        let url = mimux_wire::file_preview::mounted_url(&credential, scope.initial_path());
        self.previews.lock().await.insert(
            &credential,
            origin.server.clone(),
            file_previews::FilePreviewAccess {
                scope,
                embedding_page: origin.foreign_page().cloned(),
                connection,
            },
            Instant::now(),
        );
        Ok(url)
    }

    /// Grants the calling device's connection the mounted app, at the authority `origin` reached,
    /// reusing the device's live grant for the same app and project.
    pub(crate) async fn issue_app_grant(
        &self,
        mounted: mimux_application::apps::mount_app::MountedApp,
        origin: &ConnectionRequestOrigin,
        connection: ConnectionAccess,
    ) -> anyhow::Result<app_grants::IssuedAppGrant> {
        let new_credential = mimux_infra::connections::generate_credential()?;
        Ok(self.apps.lock().await.issue(
            new_credential,
            origin.server.clone(),
            app_grants::AppGrantAccess {
                app: mounted.app,
                project_path: mounted.project_path,
                embedding_page: origin.foreign_page().cloned(),
                connection,
            },
            tokio::time::Instant::now(),
        ))
    }

    async fn authenticate(
        &self,
        headers: &axum::http::HeaderMap,
        origin: Option<&ConnectionRequestOrigin>,
    ) -> Result<Option<ConnectionAccess>, ConnectionError> {
        let bearer = headers
            .get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "));
        let unlock = headers
            .get(mimux_wire::device_lock::UNLOCK_HEADER)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| UnlockToken::parse(value.to_owned()).ok());
        let cookie = headers
            .get(header::COOKIE)
            .and_then(|value| value.to_str().ok())
            .and_then(|cookies| {
                cookies
                    .split(';')
                    .map(str::trim)
                    .find_map(|cookie| cookie.strip_prefix("mimux_session="))
            });
        // A page sends its bearer credential to every box and the box that served it also holds
        // its cookie, which still admits the page when the bearer credential no longer does.
        let candidates = [
            bearer.map(|value| (value, CredentialCarrier::Bearer)),
            cookie.map(|value| (value, CredentialCarrier::Cookie)),
        ];
        let mut devices = self.devices.lock().await;
        for (value, carrier) in candidates.into_iter().flatten() {
            let Ok(credential) = ConnectionCredential::parse(value.to_owned()) else {
                continue;
            };
            let hash = credential_hash(&credential);
            if carrier == CredentialCarrier::Bearer && hash == self.host_hash {
                return Ok(Some(ConnectionAccess::host()));
            }
            let Some(AuthenticatedPairedDevice { device, passcode }) =
                authenticate::execute(hash, &self.database).await?
            else {
                continue;
            };
            // A cookie needs the page that paired it; a bearer credential needs it only when a
            // page sends it, since native clients send no page origin.
            let page_matches = origin.map(|origin| origin.page == device.origin);
            if page_matches == Some(false)
                || (carrier == CredentialCarrier::Cookie && page_matches.is_none())
            {
                continue;
            }
            // A device whose passcode this request did not prove stays locked, whatever other
            // credential it carries.
            let (lock, unlock_expires_at) = match &passcode {
                DevicePasscodeState::Absent => (AccessLock::NotRequired { cleared_at: None }, None),
                DevicePasscodeState::Cleared { at } => (
                    AccessLock::NotRequired {
                        cleared_at: Some(*at),
                    },
                    None,
                ),
                DevicePasscodeState::Set(secrets) => match unlock.as_ref().and_then(|token| {
                    verify_unlock_token(
                        token,
                        &device.id,
                        &secrets.unlock_key,
                        jiff::Timestamp::now(),
                    )
                }) {
                    Some(expires_at) => (AccessLock::Unlocked, Some(expires_at)),
                    None => (AccessLock::Locked, None),
                },
            };
            let cancellation = devices.entry(device.id.clone()).or_default().clone();
            return Ok(Some(ConnectionAccess {
                device: Some(AuthenticatedDevice {
                    id: device.id,
                    label: device.label,
                }),
                lock,
                cancellation: ConnectionCancellation {
                    device: cancellation,
                    unlock_expires_at,
                    listener: CancellationToken::new(),
                },
            }));
        }
        Ok(None)
    }

    pub(crate) async fn revoke(&self, device: PairedDeviceId) -> Result<(), tonic::Status> {
        let mut devices = self.devices.lock().await;
        revoke_device::execute(device.clone(), &self.database)
            .await
            .map_err(|error| crate::grpc::connections::connection_status(&error))?;
        if let Some(cancellation) = devices.remove(&device) {
            cancellation.cancel();
        }
        self.pairing_changes.send_replace(());
        Ok(())
    }

    /// Sets the device's passcode, or clears it without `secrets`, and ends the device's sessions,
    /// which it unlocks again under the new passcode. Authentication reads the passcode under the
    /// same lock, so a session it admits later finds the new one.
    pub(crate) async fn change_device_passcode(
        &self,
        device: PairedDeviceId,
        secrets: Option<PairedDevicePasscodeSecretsValue>,
        now_seconds: i64,
    ) -> Result<(), ConnectionError> {
        let mut devices = self.devices.lock().await;
        match secrets {
            Some(secrets) => {
                set_device_passcode::execute(
                    SetDevicePasscode {
                        device_id: device.clone(),
                        secrets,
                        now_seconds,
                    },
                    &self.database,
                )
                .await?;
            }
            None => {
                clear_device_passcode::execute(
                    ClearDevicePasscode {
                        device_id: device.clone(),
                        now_seconds,
                    },
                    &self.database,
                )
                .await?;
            }
        }
        if let Some(cancellation) = devices.remove(&device) {
            cancellation.cancel();
        }
        self.pairing_changes.send_replace(());
        Ok(())
    }

    /// Ends the sessions and streams of a device whose row another writer deleted or whose
    /// passcode it changed, as a change replicated from a peer does. Authentication reads the
    /// rows under the same lock, so a session it admits later finds the change.
    pub(crate) async fn end_device_sessions(&self, device: &PairedDeviceId) {
        if let Some(cancellation) = self.devices.lock().await.remove(device) {
            cancellation.cancel();
        }
        self.pairing_changes.send_replace(());
    }

    /// Takes a pairing attempt for `client`, unless its own or every client's attempts are used up.
    pub(crate) async fn admit_pairing(
        &self,
        client: pairing_attempts::PairingClient,
    ) -> Result<(), tonic::Status> {
        self.pairing_attempts
            .lock()
            .await
            .take(client, Instant::now())
            .map_err(|pairing_attempts::PairingAttemptsExhausted| {
                crate::grpc::connections::connection_error(
                    tonic::Code::ResourceExhausted,
                    "Too many pairing attempts. Try again in one minute.",
                    mimux_wire::pb::ErrorReason::PairingAttemptsExhausted,
                )
            })
    }

    /// Reads this box's Tailscale Serve mapping through the CLI, noting its name for the loopback
    /// listener.
    pub(crate) async fn tailscale_status(&self) -> mimux_models::connections::TailscaleServeReport {
        let report = self.tailscale.status().await;
        self.loopback_hosts.note_tailscale_access(&report.access);
        report
    }

    /// Enables or disables the Mimux Serve mapping through the CLI, noting the resulting name for
    /// the loopback listener.
    pub(crate) async fn set_tailscale_access(
        &self,
        enabled: bool,
    ) -> Result<
        mimux_models::connections::TailscaleServeReport,
        mimux_infra::connections::tailscale::SetTailscaleAccessError,
    > {
        let report = self.tailscale.set_enabled(enabled).await?;
        self.loopback_hosts.note_tailscale_access(&report.access);
        Ok(report)
    }
}

/// How a request carried a credential.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum CredentialCarrier {
    Bearer,
    Cookie,
}

/// What answers a request: a route, such as each gRPC service, or the client asset fallback,
/// which answers every path no route matches.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum RequestHandler {
    Route,
    AndroidApp,
    ClientAssets,
}

impl RequestHandler {
    /// Axum names the matched route only for a request one of its routes answers, including in
    /// middleware the router's `layer` applies.
    fn from_request(request: &Request) -> Self {
        match request
            .extensions()
            .get::<axum::extract::MatchedPath>()
            .map(axum::extract::MatchedPath::as_str)
        {
            Some(mimux_wire::android_app::RELEASE_PATH | mimux_wire::android_app::APK_ROUTE) => {
                Self::AndroidApp
            }
            Some(_) => Self::Route,
            None => Self::ClientAssets,
        }
    }
}

/// The RPCs a browser calls before pairing.
const PUBLIC_RPC_PATHS: [&str; 2] = [
    "/mimux.v1.ConnectionService/GetConnectionAuthentication",
    "/mimux.v1.ConnectionService/PairDevice",
];

/// The RPCs a locked device reaches: the pairing check, which reports it locked, unlocking, and
/// exchanging a new pairing code, which any browser may do and which reads no credential.
const LOCKED_RPC_PATHS: [&str; 3] = [
    "/mimux.v1.ConnectionService/GetConnectionAuthentication",
    "/mimux.v1.ConnectionService/UnlockDevice",
    "/mimux.v1.ConnectionService/PairDevice",
];

/// A route behind connection authentication, which decides how its rejections are encoded.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ProtectedRoute {
    /// An RPC a browser calls before pairing, so a missing credential is not a rejection.
    PublicRpc,
    /// Every other API or RPC route; rejections are gRPC statuses.
    Rpc,
    /// Native preview navigation; rejections are readable HTTP responses.
    FilePreview,
    MountedFilePreview,
    /// Any request under an app grant; the grant is its only credential, and it holds none of
    /// the shared admission permits.
    MountedApp,
}

impl ProtectedRoute {
    /// Protects every request except reads of the client assets and of the Android app's builds,
    /// which return `None`, and [`PUBLIC_RPC_PATHS`], so a route nothing lists, such as a new
    /// module's service, needs a credential. A phone checks for builds before anything pairs it,
    /// and Android installs one only when its signature matches the installed app's.
    fn classify(method: &Method, path: &str, handler: RequestHandler) -> Option<Self> {
        if path.starts_with(mimux_wire::apps::MOUNT_PREFIX) {
            return Some(Self::MountedApp);
        }
        let read = matches!(*method, Method::GET | Method::HEAD);
        if read {
            if matches!(
                path,
                mimux_wire::file_preview::PATH | mimux_wire::file_preview::MOUNT_PATH
            ) {
                return Some(Self::FilePreview);
            }
            if path.starts_with(mimux_wire::file_preview::MOUNT_PREFIX) {
                return Some(Self::MountedFilePreview);
            }
            if handler == RequestHandler::AndroidApp {
                return None;
            }
        }
        if handler == RequestHandler::ClientAssets && (read || *method == Method::OPTIONS) {
            return None;
        }
        Some(if PUBLIC_RPC_PATHS.contains(&path) {
            Self::PublicRpc
        } else {
            Self::Rpc
        })
    }

    /// Whether a request of a locked device reaches the route at `path`.
    fn admits_locked(self, path: &str) -> bool {
        matches!(self, Self::PublicRpc | Self::Rpc) && LOCKED_RPC_PATHS.contains(&path)
    }

    fn reject(self, rejection: ProtectRejection) -> Response {
        match self {
            Self::PublicRpc | Self::Rpc => rejection.into_grpc_response(),
            Self::FilePreview | Self::MountedFilePreview | Self::MountedApp => {
                rejection.into_preview_response()
            }
        }
    }
}

#[derive(Debug, thiserror::Error)]
enum ProtectRejection {
    #[error("Too many concurrent requests. Retry shortly.")]
    Overloaded,
    #[error("Pair this browser to continue.")]
    Unpaired,
    #[error("Unlock this device with its passcode to continue.")]
    DeviceLocked,
    #[error(
        "This preview has expired or is unavailable. Restore the original file or reopen the preview."
    )]
    PreviewUnavailable,
    #[error(transparent)]
    Authentication(ConnectionError),
}

impl ProtectRejection {
    fn into_grpc_response(self) -> Response {
        let status = match &self {
            Self::Overloaded => tonic::Status::resource_exhausted(self.to_string()),
            Self::Unpaired | Self::PreviewUnavailable => {
                tonic::Status::unauthenticated(self.to_string())
            }
            Self::DeviceLocked => crate::grpc::connections::connection_error(
                tonic::Code::PermissionDenied,
                self.to_string(),
                mimux_wire::pb::ErrorReason::DeviceLocked,
            ),
            Self::Authentication(error) => crate::grpc::connections::connection_status(error),
        };
        status.into_http()
    }

    fn into_preview_response(self) -> Response {
        let code = match &self {
            Self::Overloaded | Self::Authentication(ConnectionError::Capacity) => {
                StatusCode::TOO_MANY_REQUESTS
            }
            Self::Unpaired | Self::Authentication(ConnectionError::InvalidPairing) => {
                StatusCode::UNAUTHORIZED
            }
            Self::PreviewUnavailable => StatusCode::GONE,
            Self::DeviceLocked => StatusCode::FORBIDDEN,
            Self::Authentication(
                ConnectionError::InvalidStoredValue(_)
                | ConnectionError::InvalidStoredPasscode
                | ConnectionError::DeviceNotFound,
            ) => StatusCode::INTERNAL_SERVER_ERROR,
            Self::Authentication(
                error @ (ConnectionError::Database(_) | ConnectionError::Clock),
            ) => {
                tracing::warn!(%error, "connection operation failed");
                StatusCode::INTERNAL_SERVER_ERROR
            }
        };
        let mut response = crate::http::file_preview::error_response(code, &self.to_string());
        if matches!(self, Self::DeviceLocked) {
            response.headers_mut().insert(
                mimux_wire::device_lock::ERROR_REASON_HEADER,
                header::HeaderValue::from_static(
                    mimux_wire::device_lock::ERROR_REASON_HEADER_DEVICE_LOCKED,
                ),
            );
        }
        response
    }
}

/// Admits pages on this server's site, the hosts of one installed client's workspace.
fn same_site_page() -> tower_http::cors::AllowOrigin {
    tower_http::cors::AllowOrigin::predicate(|origin, request| {
        origin
            .to_str()
            .ok()
            .and_then(|origin| ConnectionOrigin::parse(origin).ok())
            .zip(request_authority(&request.uri, &request.headers))
            .and_then(|(page, authority)| ConnectionRequestOrigin::from_page(page, authority))
            .is_some()
    })
}

/// Lets a client installed on another host of this site read responses. Credentials stay bound
/// to the origin that paired them, so allowing an origin here grants no access by itself.
pub(crate) fn cross_origin_layer() -> tower_http::cors::CorsLayer {
    use tower_http::cors::{AllowHeaders, CorsLayer};

    CorsLayer::new()
        .allow_origin(same_site_page())
        .allow_credentials(true)
        .allow_methods([Method::GET, Method::POST])
        .allow_headers(AllowHeaders::mirror_request())
        .expose_headers([
            header::HeaderName::from_static("grpc-status"),
            header::HeaderName::from_static("grpc-message"),
            header::HeaderName::from_static("grpc-status-details-bin"),
            header::HeaderName::from_static(mimux_wire::device_lock::ERROR_REASON_HEADER),
        ])
        .max_age(std::time::Duration::from_secs(600))
}

/// Lets the service worker of a client installed on another host of this site download this
/// server's client, which needs no credential, and read the shell's build and content security
/// policy, which it keeps on the shell it holds. Assets name no `Vary`, since the worker matches
/// its cached assets by it and module script requests send `Origin`.
pub(crate) fn asset_cross_origin_layer() -> tower_http::cors::CorsLayer {
    tower_http::cors::CorsLayer::new()
        .allow_origin(same_site_page())
        .allow_methods([Method::GET])
        .expose_headers([
            crate::http::assets::SHELL_BUILD_COMMIT_HEADER,
            crate::http::assets::SHELL_BUILD_COMMITTED_AT_HEADER,
            header::CONTENT_SECURITY_POLICY,
        ])
        .vary(Vec::<header::HeaderName>::new())
}

pub(crate) async fn protect(
    State(security): State<ConnectionSecurity>,
    mut request: Request,
    next: Next,
) -> Response {
    let Some(route) = ProtectedRoute::classify(
        request.method(),
        request.uri().path(),
        RequestHandler::from_request(&request),
    ) else {
        return next.run(request).await;
    };
    if route == ProtectedRoute::MountedApp {
        return authorize_app_request(&security, request, next).await;
    }
    let Ok(_admission) = security.admission.try_acquire() else {
        return route.reject(ProtectRejection::Overloaded);
    };
    let authority = request_authority(request.uri(), request.headers());
    if route == ProtectedRoute::MountedFilePreview {
        let credential = request
            .uri()
            .path()
            .strip_prefix(mimux_wire::file_preview::MOUNT_PREFIX)
            .and_then(|path| path.split_once('/'))
            .filter(|(_, path)| !path.is_empty())
            .map(|(credential, _)| credential)
            .and_then(|value| ConnectionCredential::parse(value.to_owned()).ok());
        let Some(credential) = credential else {
            return route.reject(ProtectRejection::PreviewUnavailable);
        };
        let preview =
            security
                .previews
                .lock()
                .await
                .authorize(&credential, authority, Instant::now());
        let Some(mut preview) = preview else {
            return route.reject(ProtectRejection::PreviewUnavailable);
        };
        if let Some(listener) = request.extensions().get::<ListenerCancellation>() {
            preview.connection.cancellation.listener = listener.0.clone();
        }
        request.extensions_mut().insert(preview.connection.clone());
        request.extensions_mut().insert(preview);
        request.extensions_mut().insert(credential);
        return next.run(request).await;
    }
    // GET frame navigations omit Origin. The preview sends only its parent's origin as Referer.
    let origin_header = request.headers().get(header::ORIGIN).or_else(|| {
        (route == ProtectedRoute::FilePreview)
            .then(|| request.headers().get(header::REFERER))
            .flatten()
    });
    if let Some(origin) = origin_header
        .and_then(|value| value.to_str().ok())
        .and_then(|value| ConnectionOrigin::parse(value).ok())
        .zip(authority)
        .and_then(|(page, authority)| ConnectionRequestOrigin::from_page(page, authority))
    {
        request.extensions_mut().insert(origin);
    }
    let access = match security
        .authenticate(
            request.headers(),
            request.extensions().get::<ConnectionRequestOrigin>(),
        )
        .await
    {
        Ok(access) => access,
        Err(error) => return route.reject(ProtectRejection::Authentication(error)),
    };
    match access {
        Some(access)
            if access.lock == AccessLock::Locked && !route.admits_locked(request.uri().path()) =>
        {
            return route.reject(ProtectRejection::DeviceLocked);
        }
        Some(mut access) => {
            if let Some(listener) = request.extensions().get::<ListenerCancellation>() {
                access.cancellation.listener = listener.0.clone();
            }
            request.extensions_mut().insert(access);
            request.extensions_mut().insert(security.clone());
        }
        None if route != ProtectedRoute::PublicRpc => {
            return route.reject(ProtectRejection::Unpaired);
        }
        None => {}
    }
    next.run(request).await
}

/// Answers an app frame's preflight, or passes a request its grant authorizes on with the grant;
/// an unknown, expired or revoked grant, or one issued at another authority, is gone.
async fn authorize_app_request(
    security: &ConnectionSecurity,
    mut request: Request,
    next: Next,
) -> Response {
    if request.method() == Method::OPTIONS {
        return crate::http::apps::preflight_response();
    }
    let credential = request
        .uri()
        .path()
        .strip_prefix(mimux_wire::apps::MOUNT_PREFIX)
        .and_then(|path| path.split_once('/'))
        .and_then(|(credential, _)| ConnectionCredential::parse(credential.to_owned()).ok());
    let authority = request_authority(request.uri(), request.headers()).map(str::to_owned);
    let now = tokio::time::Instant::now();
    let Some(credential) = credential else {
        tracing::debug!(
            status = 410,
            "refused an app frame request: its path holds no grant"
        );
        return app_grant_gone(&request);
    };
    let grant = security
        .apps
        .lock()
        .await
        .authorize(&credential, authority.as_deref(), now);
    let mut grant = match grant {
        Ok(grant) => grant,
        Err(refusal) => {
            log_app_grant_refusal(security, refusal, authority.as_deref(), now).await;
            return app_grant_gone(&request);
        }
    };
    if let Some(listener) = request.extensions().get::<ListenerCancellation>() {
        grant.access.connection.cancellation.listener = listener.0.clone();
    }
    request.extensions_mut().insert(grant);
    next.run(request).await
}

fn app_grant_gone(request: &Request) -> Response {
    crate::http::apps::error_response(
        StatusCode::GONE,
        crate::http::apps::GRANT_GONE_MESSAGE,
        request.headers(),
    )
}

/// Logs why a grant authorized no app frame request, never the grant; refusals of unknown grants
/// pass the refusal log's bound, since any client can cause them.
async fn log_app_grant_refusal(
    security: &ConnectionSecurity,
    refusal: app_grants::AppGrantRefusal,
    authority: Option<&str>,
    now: tokio::time::Instant,
) {
    let authority = authority_for_log(authority.unwrap_or_default());
    match refusal {
        app_grants::AppGrantRefusal::Unknown => {
            let Some(unlogged_refusals_before) =
                security.app_grant_refusal_log.lock().await.admit(now)
            else {
                return;
            };
            tracing::info!(
                status = 410,
                authority,
                unlogged_refusals_before,
                "refused an app frame request: its grant is unknown, expired or revoked"
            );
        }
        app_grants::AppGrantRefusal::OtherAuthority { app } => tracing::info!(
            status = 410,
            %app,
            authority,
            "refused an app frame request: its grant was issued at another address"
        ),
    }
}

/// The start of a request's authority, which the client chose, short enough for a log line.
fn authority_for_log(authority: &str) -> &str {
    authority
        .char_indices()
        .nth(AUTHORITY_LOGGED_CHARS_MAX)
        .map_or(authority, |(end, _)| &authority[..end])
}

pub mod command;
pub(crate) mod lan;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logs_keep_only_the_start_of_a_long_authority() {
        assert_eq!(
            authority_for_log("laptop.tail1234.ts.net:7681"),
            "laptop.tail1234.ts.net:7681"
        );
        let long = "é".repeat(AUTHORITY_LOGGED_CHARS_MAX + 40);
        assert_eq!(
            authority_for_log(&long),
            "é".repeat(AUTHORITY_LOGGED_CHARS_MAX)
        );
    }

    #[test]
    fn pages_are_accepted_only_on_the_server_site() {
        let accepted = |page: &str, authority: &str| {
            ConnectionRequestOrigin::from_page(ConnectionOrigin::parse(page).unwrap(), authority)
                .map(|origin| origin.server.as_str().to_owned())
        };
        assert_eq!(
            accepted("https://desktop.tail1234.ts.net", "laptop.tail1234.ts.net").as_deref(),
            Some("https://laptop.tail1234.ts.net")
        );
        assert_eq!(
            accepted("http://127.0.0.1:7681", "127.0.0.1:7682").as_deref(),
            Some("http://127.0.0.1:7682")
        );
        for (page, authority) in [
            ("https://desktop.tail1234.ts.net", "laptop.tail5678.ts.net"),
            ("https://attacker.example", "laptop.tail1234.ts.net"),
            ("http://127.0.0.2:7681", "127.0.0.1:7681"),
            ("http://home.mimux.localhost:7681", "127.0.0.1:7681"),
        ] {
            assert_eq!(accepted(page, authority), None, "{page} -> {authority}");
        }
    }

    #[test]
    fn requests_need_a_credential_unless_listed_public() {
        use RequestHandler::{ClientAssets, Route};
        let preview = mimux_wire::file_preview::PATH;
        for (method, path, handler, route) in [
            (Method::GET, "/", ClientAssets, None),
            (Method::GET, "/assets/app.js", ClientAssets, None),
            (Method::HEAD, "/files/notes", ClientAssets, None),
            (Method::OPTIONS, "/assets/app.js", ClientAssets, None),
            (Method::POST, "/", ClientAssets, Some(ProtectedRoute::Rpc)),
            (
                Method::POST,
                "/future.v1.UnknownService/Method",
                ClientAssets,
                Some(ProtectedRoute::Rpc),
            ),
            (
                Method::POST,
                "/future.v1.UnlistedService/Method",
                Route,
                Some(ProtectedRoute::Rpc),
            ),
            (
                Method::GET,
                "/future.v1.UnlistedService/Method",
                Route,
                Some(ProtectedRoute::Rpc),
            ),
            (
                Method::GET,
                preview,
                Route,
                Some(ProtectedRoute::FilePreview),
            ),
            (
                Method::HEAD,
                preview,
                Route,
                Some(ProtectedRoute::FilePreview),
            ),
            (Method::POST, preview, Route, Some(ProtectedRoute::Rpc)),
            (
                Method::GET,
                "/api/files/preview/grant/",
                ClientAssets,
                Some(ProtectedRoute::MountedFilePreview),
            ),
            (
                Method::POST,
                "/mimux.v1.ConnectionService/PairDevice",
                Route,
                Some(ProtectedRoute::PublicRpc),
            ),
            (
                Method::POST,
                "/mimux.v1.ConnectionService/GetConnectionAuthentication",
                Route,
                Some(ProtectedRoute::PublicRpc),
            ),
            (
                Method::POST,
                "/mimux.v1.ConnectionService/ListPairedDevices",
                Route,
                Some(ProtectedRoute::Rpc),
            ),
            (
                Method::POST,
                "/grpc.health.v1.Health/Check",
                Route,
                Some(ProtectedRoute::Rpc),
            ),
            (
                Method::GET,
                "/api/apps/grant/rounds/",
                Route,
                Some(ProtectedRoute::MountedApp),
            ),
            (
                Method::OPTIONS,
                "/api/apps/grant/rounds/note",
                Route,
                Some(ProtectedRoute::MountedApp),
            ),
            (
                Method::DELETE,
                "/api/apps/grant/",
                ClientAssets,
                Some(ProtectedRoute::MountedApp),
            ),
        ] {
            assert_eq!(
                ProtectedRoute::classify(&method, path, handler),
                route,
                "{method} {path} {handler:?}"
            );
        }
    }

    #[test]
    fn public_android_downloads_do_not_exempt_writes_or_other_routes() {
        for (method, path, handler) in [
            (Method::GET, "/android-app/private", RequestHandler::Route),
            (
                Method::POST,
                mimux_wire::android_app::RELEASE_PATH,
                RequestHandler::AndroidApp,
            ),
        ] {
            assert_eq!(
                ProtectedRoute::classify(&method, path, handler),
                Some(ProtectedRoute::Rpc),
                "{method} {path}"
            );
        }
    }

    #[test]
    fn locked_devices_reach_only_the_pairing_check_unlocking_and_pairing_again() {
        use RequestHandler::Route;
        for (method, path, admitted) in [
            (
                Method::POST,
                "/mimux.v1.ConnectionService/GetConnectionAuthentication",
                true,
            ),
            (
                Method::POST,
                "/mimux.v1.ConnectionService/UnlockDevice",
                true,
            ),
            (Method::POST, "/mimux.v1.ConnectionService/PairDevice", true),
            (
                Method::POST,
                "/mimux.v1.ConnectionService/IssuePairingCredential",
                false,
            ),
            (
                Method::POST,
                "/mimux.v1.ConnectionService/OpenStreamConnection",
                false,
            ),
            (Method::POST, "/mimux.v1.ProjectService/ListProjects", false),
            (Method::GET, mimux_wire::file_preview::PATH, false),
        ] {
            let route = ProtectedRoute::classify(&method, path, Route).unwrap();
            assert_eq!(route.admits_locked(path), admitted, "{method} {path}");
        }
    }

    #[tokio::test]
    async fn the_matched_route_distinguishes_public_reads_from_protected_routes() {
        use tower::ServiceExt as _;

        let router = axum::Router::new()
            .route(
                "/future.v1.Service/{*rest}",
                axum::routing::any(|| async {}),
            )
            .route(
                mimux_wire::android_app::RELEASE_PATH,
                axum::routing::get(|| async {}),
            )
            .route(
                mimux_wire::android_app::APK_ROUTE,
                axum::routing::get(|| async {}),
            )
            .route("/android-app/private", axum::routing::get(|| async {}))
            .fallback(|| async {})
            .layer(axum::middleware::from_fn(
                |request: Request, _next: Next| async move {
                    format!("{:?}", RequestHandler::from_request(&request))
                },
            ));
        for (method, path, handler) in [
            (
                Method::POST,
                "/future.v1.Service/Method",
                RequestHandler::Route,
            ),
            (
                Method::GET,
                "/future.v1.Service/Method",
                RequestHandler::Route,
            ),
            (
                Method::POST,
                "/future.v1.Other/Method",
                RequestHandler::ClientAssets,
            ),
            (Method::GET, "/", RequestHandler::ClientAssets),
            (
                Method::GET,
                mimux_wire::android_app::RELEASE_PATH,
                RequestHandler::AndroidApp,
            ),
            (
                Method::GET,
                "/android-app/releases/1/x86",
                RequestHandler::AndroidApp,
            ),
            (Method::GET, "/android-app/private", RequestHandler::Route),
        ] {
            let request = Request::builder()
                .method(&method)
                .uri(path)
                .body(axum::body::Body::empty())
                .unwrap();
            let response = router.clone().oneshot(request).await.unwrap();
            let body = axum::body::to_bytes(response.into_body(), 64)
                .await
                .unwrap();
            assert_eq!(body, format!("{handler:?}"), "{method} {path}");
        }
    }

    #[test]
    fn every_module_service_requires_a_credential() {
        for service in gtl_server::SERVICE_NAMES
            .iter()
            .chain(&pwf_server::SERVICE_NAMES)
        {
            let path = format!("/{service}/Method");
            assert_eq!(
                ProtectedRoute::classify(&Method::POST, &path, RequestHandler::Route),
                Some(ProtectedRoute::Rpc),
                "{path}"
            );
        }
    }
}
