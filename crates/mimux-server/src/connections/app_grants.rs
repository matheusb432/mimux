//! Grants that let a sandboxed frame reach one local app, apart from preview grants because an
//! app page stays open while the user works in it.

use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use mimux_infra::connections::credential_hash;
use mimux_models::{
    apps::{APP_GRANT_IDLE_LIFETIME, APP_GRANT_LIFETIME_MAX, AppId, AppPath},
    connections::{ConnectionCredential, ConnectionOrigin},
};
// Tokio's clock, which tests pause, because the end of a streaming response reads it.
use tokio::time::Instant;

use super::ConnectionAccess;

const APP_GRANTS_MAX: usize = 128;
const APP_GRANTS_PER_DEVICE_MAX: usize = 16;
/// A mount reuses a grant only while this much of its lifetime remains, so the frame does not
/// need another mount soon after.
const APP_GRANT_REUSE_LIFETIME_LEFT_MIN: Duration = Duration::from_hours(2);
const APP_GRANT_REFUSAL_LOG_WINDOW: Duration = Duration::from_mins(1);
const APP_GRANT_REFUSALS_LOGGED_PER_WINDOW_MAX: u32 = 10;

/// What one grant authorizes.
#[derive(Clone)]
pub(crate) struct AppGrantAccess {
    pub(crate) app: AppId,
    /// The project the app was opened for, sent to it on every request.
    pub(crate) project_path: Option<AppPath>,
    /// The page another computer served that mounted the frame, which may embed it.
    pub(crate) embedding_page: Option<ConnectionOrigin>,
    pub(crate) connection: ConnectionAccess,
}

/// A request a live grant authorized.
#[derive(Clone)]
pub(crate) struct AuthorizedAppGrant {
    pub(crate) access: AppGrantAccess,
    /// The grant's use, which the request's response holds while it streams.
    pub(crate) grant_use: AppGrantUse,
}

/// Why no grant authorized a request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum AppGrantRefusal {
    /// No live grant holds the credential: it is unknown, expired or revoked, or went with a
    /// restart or the grants' bounds.
    Unknown,
    /// The live grant holding the credential was issued at another authority.
    OtherAuthority { app: AppId },
}

/// Bounds the log lines that refusals of unknown grants write, since any client that reaches the
/// server can cause them: the first few in each window are logged, and the others counted.
#[derive(Debug, Default)]
pub(crate) struct AppGrantRefusalLog {
    window_started_at: Option<Instant>,
    logged_in_window: u32,
    unlogged: u64,
}

impl AppGrantRefusalLog {
    /// Notes a refusal at `now`: `Some` with how many refusals went unlogged since the last
    /// logged one when this one is to be logged, or `None` once the window's lines are spent.
    pub(crate) fn admit(&mut self, now: Instant) -> Option<u64> {
        if self.window_started_at.is_none_or(|started_at| {
            now.saturating_duration_since(started_at) >= APP_GRANT_REFUSAL_LOG_WINDOW
        }) {
            self.window_started_at = Some(now);
            self.logged_in_window = 0;
        }
        if self.logged_in_window >= APP_GRANT_REFUSALS_LOGGED_PER_WINDOW_MAX {
            self.unlogged = self.unlogged.saturating_add(1);
            return None;
        }
        self.logged_in_window += 1;
        Some(std::mem::take(&mut self.unlogged))
    }
}

/// When a grant was last used and how many of its responses stream now, shared between the grant
/// and those responses.
#[derive(Clone)]
pub(crate) struct AppGrantUse(Arc<Mutex<AppGrantUseState>>);

struct AppGrantUseState {
    used_at: Instant,
    responses_streaming: usize,
}

impl AppGrantUse {
    pub(crate) fn new(now: Instant) -> Self {
        Self(Arc::new(Mutex::new(AppGrantUseState {
            used_at: now,
            responses_streaming: 0,
        })))
    }

    fn state(&self) -> MutexGuard<'_, AppGrantUseState> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Notes a use at `now`; a use noted later stays the last.
    fn touch(&self, now: Instant) {
        let mut state = self.state();
        state.used_at = state.used_at.max(now);
    }

    /// Whether the grant has gone unused for its idle lifetime by `now`; a response streaming
    /// under it keeps it in use.
    pub(crate) fn is_idle(&self, now: Instant) -> bool {
        let state = self.state();
        state.responses_streaming == 0
            && now.saturating_duration_since(state.used_at) >= APP_GRANT_IDLE_LIFETIME
    }

    /// Keeps the grant in use until the returned response stream drops.
    pub(crate) fn stream(&self) -> AppGrantStream {
        self.state().responses_streaming += 1;
        AppGrantStream(self.clone())
    }
}

/// A response streaming under a grant: it keeps the grant in use, and its end counts as a use.
pub(crate) struct AppGrantStream(AppGrantUse);

impl Drop for AppGrantStream {
    fn drop(&mut self) {
        let mut state = self.0.state();
        state.responses_streaming = state.responses_streaming.saturating_sub(1);
        state.used_at = state.used_at.max(Instant::now());
    }
}

/// The grant a mount answers with.
pub(crate) struct IssuedAppGrant {
    pub(crate) credential: ConnectionCredential,
    /// How long ago the grant was issued, since a reused grant keeps its issue lifetime.
    pub(crate) age: Duration,
}

struct AppGrant {
    credential: ConnectionCredential,
    hash: [u8; 32],
    origin: ConnectionOrigin,
    issued_at: Instant,
    grant_use: AppGrantUse,
    access: AppGrantAccess,
}

impl AppGrant {
    fn is_live(&self, now: Instant) -> bool {
        !self.grant_use.is_idle(now)
            && now.saturating_duration_since(self.issued_at) < APP_GRANT_LIFETIME_MAX
            && !self.access.connection.cancellation.is_cancelled()
    }

    /// Whether a mount by the same device for the same app and project at `origin` may answer
    /// with this grant, which keeps the frame's URLs, and so the browser's cache, across mounts.
    fn is_reusable(
        &self,
        origin: &ConnectionOrigin,
        access: &AppGrantAccess,
        now: Instant,
    ) -> bool {
        self.origin == *origin
            && self.access.connection.device == access.connection.device
            && self.access.app == access.app
            && self.access.project_path == access.project_path
            && now.saturating_duration_since(self.issued_at) + APP_GRANT_REUSE_LIFETIME_LEFT_MIN
                <= APP_GRANT_LIFETIME_MAX
    }
}

/// The live grants, oldest issued first.
#[derive(Default)]
pub(super) struct AppGrants {
    grants: VecDeque<AppGrant>,
}

impl AppGrants {
    /// Answers a mount with the device's live grant for the same app, project and origin, binding
    /// it to the mount's connection and sliding its idle lifetime, or else issues
    /// `new_credential` as a grant.
    pub(super) fn issue(
        &mut self,
        new_credential: ConnectionCredential,
        origin: ConnectionOrigin,
        access: AppGrantAccess,
        now: Instant,
    ) -> IssuedAppGrant {
        self.prune(now);
        if let Some(grant) = self
            .grants
            .iter_mut()
            .rev()
            .find(|grant| grant.is_reusable(&origin, &access, now))
        {
            grant.grant_use.touch(now);
            grant.access = access;
            return IssuedAppGrant {
                credential: grant.credential.clone(),
                age: now.saturating_duration_since(grant.issued_at),
            };
        }
        let device = &access.connection.device;
        let same_device = |grant: &AppGrant| &grant.access.connection.device == device;
        if self
            .grants
            .iter()
            .filter(|grant| same_device(grant))
            .count()
            >= APP_GRANTS_PER_DEVICE_MAX
            && let Some(index) = self.grants.iter().position(same_device)
        {
            self.grants.remove(index);
        }
        if self.grants.len() >= APP_GRANTS_MAX {
            self.grants.pop_front();
        }
        self.grants.push_back(AppGrant {
            hash: credential_hash(&new_credential),
            credential: new_credential.clone(),
            origin,
            issued_at: now,
            grant_use: AppGrantUse::new(now),
            access,
        });
        IssuedAppGrant {
            credential: new_credential,
            age: Duration::ZERO,
        }
    }

    /// Authorizes a request that reached `authority`, sliding the grant's idle lifetime.
    pub(super) fn authorize(
        &mut self,
        credential: &ConnectionCredential,
        authority: Option<&str>,
        now: Instant,
    ) -> Result<AuthorizedAppGrant, AppGrantRefusal> {
        self.prune(now);
        let hash = credential_hash(credential);
        let grant = self
            .grants
            .iter()
            .find(|grant| grant.hash == hash)
            .ok_or(AppGrantRefusal::Unknown)?;
        if Some(grant.origin.authority()) != authority {
            return Err(AppGrantRefusal::OtherAuthority {
                app: grant.access.app.clone(),
            });
        }
        grant.grant_use.touch(now);
        Ok(AuthorizedAppGrant {
            access: grant.access.clone(),
            grant_use: grant.grant_use.clone(),
        })
    }

    fn prune(&mut self, now: Instant) {
        self.grants.retain(|grant| grant.is_live(now));
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::connections::{AuthenticatedDevice, ConnectionLabel, PairedDeviceId};

    use super::*;
    use crate::connections::ConnectionCancellation;

    const AUTHORITY: &str = "phone.example";

    fn origin() -> ConnectionOrigin {
        ConnectionOrigin::parse(&format!("https://{AUTHORITY}")).unwrap()
    }

    fn project_access(
        device: Option<PairedDeviceId>,
        cancellation: ConnectionCancellation,
        project: &str,
    ) -> AppGrantAccess {
        AppGrantAccess {
            app: AppId::try_new("heron".to_owned()).unwrap(),
            project_path: Some(AppPath::normalize(project).unwrap()),
            embedding_page: None,
            connection: ConnectionAccess {
                device: device.map(|id| AuthenticatedDevice {
                    id,
                    label: ConnectionLabel::parse("phone".to_owned()).unwrap(),
                }),
                lock: crate::connections::AccessLock::NotRequired { cleared_at: None },
                cancellation,
            },
        }
    }

    fn access(
        device: Option<PairedDeviceId>,
        cancellation: ConnectionCancellation,
    ) -> AppGrantAccess {
        project_access(device, cancellation, "/home/ana/games")
    }

    fn credential(index: usize) -> ConnectionCredential {
        ConnectionCredential::from_bytes([u8::try_from(index).unwrap(); 32])
    }

    fn device(index: usize) -> PairedDeviceId {
        PairedDeviceId::from_credential(&credential(index))
    }

    #[test]
    fn grants_bind_their_authority_project_and_connection() {
        let cancellation = ConnectionCancellation::default();
        let now = Instant::now();
        let mut grants = AppGrants::default();
        grants.issue(
            credential(1),
            origin(),
            access(None, cancellation.clone()),
            now,
        );
        let granted = grants
            .authorize(&credential(1), Some(AUTHORITY), now)
            .unwrap();
        assert_eq!(granted.access.app.as_ref(), "heron");
        assert_eq!(
            granted.access.project_path.as_ref().map(AsRef::as_ref),
            Some("/home/ana/games")
        );
        let other_authority = AppGrantRefusal::OtherAuthority {
            app: AppId::try_new("heron".to_owned()).unwrap(),
        };
        assert_eq!(
            grants
                .authorize(&credential(1), Some("other.example"), now)
                .err(),
            Some(other_authority.clone())
        );
        assert_eq!(
            grants.authorize(&credential(1), None, now).err(),
            Some(other_authority)
        );
        assert_eq!(
            grants.authorize(&credential(2), Some(AUTHORITY), now).err(),
            Some(AppGrantRefusal::Unknown)
        );
        cancellation.device.cancel();
        assert!(
            grants
                .authorize(&credential(1), Some(AUTHORITY), now)
                .is_err()
        );
    }

    #[test]
    fn a_grant_ends_when_the_unlock_that_admitted_its_connection_expires() {
        let now = Instant::now();
        let unlocked_until = |expires_at| ConnectionCancellation {
            unlock_expires_at: Some(expires_at),
            ..ConnectionCancellation::default()
        };
        let mut grants = AppGrants::default();
        grants.issue(
            credential(1),
            origin(),
            access(
                Some(device(1)),
                unlocked_until(jiff::Timestamp::now() + jiff::SignedDuration::from_hours(1)),
            ),
            now,
        );
        grants.issue(
            credential(2),
            origin(),
            access(
                Some(device(2)),
                unlocked_until(jiff::Timestamp::now() - jiff::SignedDuration::from_secs(1)),
            ),
            now,
        );

        assert!(
            grants
                .authorize(&credential(1), Some(AUTHORITY), now)
                .is_ok()
        );
        assert_eq!(
            grants.authorize(&credential(2), Some(AUTHORITY), now).err(),
            Some(AppGrantRefusal::Unknown)
        );
    }

    #[test]
    fn use_slides_the_idle_lifetime_up_to_the_issue_lifetime() {
        let now = Instant::now();
        let mut grants = AppGrants::default();
        grants.issue(
            credential(1),
            origin(),
            access(None, ConnectionCancellation::default()),
            now,
        );
        let step = Duration::from_mins(119);
        let mut used_at = now;
        for _ in 0..12 {
            used_at += step;
            assert!(
                grants
                    .authorize(&credential(1), Some(AUTHORITY), used_at)
                    .is_ok()
            );
        }
        assert!(
            grants
                .authorize(
                    &credential(1),
                    Some(AUTHORITY),
                    now + APP_GRANT_LIFETIME_MAX
                )
                .is_err()
        );

        grants.issue(
            credential(2),
            origin(),
            access(Some(device(2)), ConnectionCancellation::default()),
            now,
        );
        assert!(
            grants
                .authorize(
                    &credential(2),
                    Some(AUTHORITY),
                    now + APP_GRANT_IDLE_LIFETIME
                )
                .is_err()
        );
    }

    #[test]
    fn a_streaming_response_keeps_its_grant_in_use_within_the_issue_lifetime() {
        let now = Instant::now();
        let mut grants = AppGrants::default();
        grants.issue(
            credential(1),
            origin(),
            access(None, ConnectionCancellation::default()),
            now,
        );
        let events = grants
            .authorize(&credential(1), Some(AUTHORITY), now)
            .unwrap()
            .grant_use
            .stream();
        for hours in [3, 6, 12, 23] {
            assert!(
                grants
                    .authorize(
                        &credential(1),
                        Some(AUTHORITY),
                        now + Duration::from_hours(hours)
                    )
                    .is_ok(),
                "{hours} hours, each over the idle lifetime after the last request"
            );
        }
        assert_eq!(
            grants
                .authorize(
                    &credential(1),
                    Some(AUTHORITY),
                    now + APP_GRANT_LIFETIME_MAX
                )
                .err(),
            Some(AppGrantRefusal::Unknown)
        );
        drop(events);
    }

    #[tokio::test(start_paused = true)]
    async fn a_grant_idles_from_when_its_last_streaming_response_ends() {
        let issued_at = Instant::now();
        let mut grants = AppGrants::default();
        grants.issue(
            credential(1),
            origin(),
            access(None, ConnectionCancellation::default()),
            issued_at,
        );
        let grant_use = grants
            .authorize(&credential(1), Some(AUTHORITY), issued_at)
            .unwrap()
            .grant_use;
        let (events, media) = (grant_use.stream(), grant_use.stream());
        drop(media);
        tokio::time::advance(Duration::from_hours(3)).await;
        assert!(
            !grant_use.is_idle(Instant::now()),
            "the events still stream"
        );
        drop(events);
        let ended_at = Instant::now();
        assert!(
            !grant_use.is_idle(ended_at + APP_GRANT_IDLE_LIFETIME - Duration::from_secs(1)),
            "the end of the last stream counts as a use"
        );
        assert_eq!(
            grants
                .authorize(
                    &credential(1),
                    Some(AUTHORITY),
                    ended_at + APP_GRANT_IDLE_LIFETIME
                )
                .err(),
            Some(AppGrantRefusal::Unknown)
        );
    }

    #[test]
    fn refusals_are_logged_a_few_a_minute_and_the_rest_counted() {
        let start = Instant::now();
        let mut log = AppGrantRefusalLog::default();
        let admitted: Vec<_> = (0..APP_GRANT_REFUSALS_LOGGED_PER_WINDOW_MAX + 5)
            .map(|_| log.admit(start))
            .collect();
        let logged = usize::try_from(APP_GRANT_REFUSALS_LOGGED_PER_WINDOW_MAX).unwrap();
        assert!(
            admitted[..logged]
                .iter()
                .all(|admitted| *admitted == Some(0))
        );
        assert!(admitted[logged..].iter().all(Option::is_none));
        assert_eq!(
            log.admit(start + APP_GRANT_REFUSAL_LOG_WINDOW - Duration::from_secs(1)),
            None
        );
        assert_eq!(
            log.admit(start + APP_GRANT_REFUSAL_LOG_WINDOW),
            Some(6),
            "the first logged in a new window counts those that went unlogged"
        );
        assert_eq!(log.admit(start + APP_GRANT_REFUSAL_LOG_WINDOW), Some(0));
    }

    #[test]
    fn mounts_reuse_the_devices_live_grant_for_the_same_app_project_and_origin() {
        let now = Instant::now();
        let mut grants = AppGrants::default();
        let phone = ConnectionCancellation::default();
        let mut issue = |index: usize, access: AppGrantAccess, at: Instant| {
            let issued = grants.issue(credential(index), origin(), access, at);
            (issued.credential.expose().to_owned(), issued.age)
        };
        let first = issue(1, access(Some(device(1)), phone.clone()), now);
        assert_eq!(first, (credential(1).expose().to_owned(), Duration::ZERO));
        let later = now + Duration::from_hours(1);
        assert_eq!(
            issue(2, access(Some(device(1)), phone.clone()), later),
            (first.0.clone(), Duration::from_hours(1))
        );
        for (index, other) in [
            (
                3,
                access(Some(device(2)), ConnectionCancellation::default()),
            ),
            (4, access(None, ConnectionCancellation::default())),
            (
                5,
                project_access(Some(device(1)), phone.clone(), "/home/ana/music"),
            ),
            (
                6,
                AppGrantAccess {
                    app: AppId::try_new("notes".to_owned()).unwrap(),
                    ..access(Some(device(1)), phone.clone())
                },
            ),
        ] {
            assert_eq!(issue(index, other, later).0, credential(index).expose());
        }

        let near_its_end = now + Duration::from_hours(23);
        let mut used_at = now;
        while used_at < near_its_end {
            used_at += Duration::from_hours(1);
            assert!(
                grants
                    .authorize(&credential(1), Some(AUTHORITY), used_at)
                    .is_ok()
            );
        }
        let renewed = grants.issue(
            credential(7),
            origin(),
            access(Some(device(1)), phone.clone()),
            near_its_end,
        );
        assert_eq!(renewed.credential.expose(), credential(7).expose());
        assert_eq!(
            grants
                .issue(
                    credential(8),
                    origin(),
                    access(Some(device(1)), phone.clone()),
                    near_its_end,
                )
                .credential
                .expose(),
            credential(7).expose()
        );

        phone.device.cancel();
        let repaired = ConnectionCancellation::default();
        assert_eq!(
            grants
                .issue(
                    credential(9),
                    origin(),
                    access(Some(device(1)), repaired),
                    near_its_end,
                )
                .credential
                .expose(),
            credential(9).expose()
        );
    }

    #[test]
    fn limits_evict_the_oldest_grants_per_device_and_overall() {
        let now = Instant::now();
        let mut grants = AppGrants::default();
        for index in 0..=APP_GRANTS_PER_DEVICE_MAX {
            grants.issue(
                credential(index),
                origin(),
                project_access(
                    None,
                    ConnectionCancellation::default(),
                    &format!("/home/ana/{index}"),
                ),
                now,
            );
        }
        assert!(
            grants
                .authorize(&credential(0), Some(AUTHORITY), now)
                .is_err()
        );
        assert!(
            grants
                .authorize(&credential(APP_GRANTS_PER_DEVICE_MAX), Some(AUTHORITY), now)
                .is_ok()
        );
        for index in 17..=APP_GRANTS_MAX + 17 {
            grants.issue(
                credential(index),
                origin(),
                access(Some(device(index)), ConnectionCancellation::default()),
                now,
            );
        }
        assert!(
            grants
                .authorize(&credential(17), Some(AUTHORITY), now)
                .is_err()
        );
        assert!(
            grants
                .authorize(&credential(APP_GRANTS_MAX + 17), Some(AUTHORITY), now)
                .is_ok()
        );
    }
}
