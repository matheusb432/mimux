//! Grants that let a sandboxed frame reach one local app, apart from preview grants because an
//! app page stays open while the user works in it.

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

use mimux_infra::connections::credential_hash;
use mimux_models::{
    apps::{APP_GRANT_IDLE_LIFETIME, APP_GRANT_LIFETIME_MAX, AppId, AppPath},
    connections::{ConnectionCredential, ConnectionOrigin},
};

use super::ConnectionAccess;

const APP_GRANTS_MAX: usize = 128;
const APP_GRANTS_PER_DEVICE_MAX: usize = 16;
/// A mount reuses a grant only while this much of its lifetime remains, so the frame does not
/// need another mount soon after.
const APP_GRANT_REUSE_LIFETIME_LEFT_MIN: Duration = Duration::from_hours(2);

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
    used_at: Instant,
    access: AppGrantAccess,
}

impl AppGrant {
    fn is_live(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.used_at) < APP_GRANT_IDLE_LIFETIME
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
            grant.used_at = now;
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
            used_at: now,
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
    ) -> Option<AppGrantAccess> {
        self.prune(now);
        let hash = credential_hash(credential);
        let grant = self
            .grants
            .iter_mut()
            .find(|grant| grant.hash == hash && Some(grant.origin.authority()) == authority)?;
        grant.used_at = now;
        Some(grant.access.clone())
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
        assert_eq!(granted.app.as_ref(), "heron");
        assert_eq!(
            granted.project_path.as_ref().map(AsRef::as_ref),
            Some("/home/ana/games")
        );
        assert!(
            grants
                .authorize(&credential(1), Some("other.example"), now)
                .is_none()
        );
        assert!(grants.authorize(&credential(1), None, now).is_none());
        assert!(
            grants
                .authorize(&credential(2), Some(AUTHORITY), now)
                .is_none()
        );
        cancellation.device.cancel();
        assert!(
            grants
                .authorize(&credential(1), Some(AUTHORITY), now)
                .is_none()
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
                    .is_some()
            );
        }
        assert!(
            grants
                .authorize(
                    &credential(1),
                    Some(AUTHORITY),
                    now + APP_GRANT_LIFETIME_MAX
                )
                .is_none()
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
                .is_none()
        );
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
            grants.authorize(&credential(1), Some(AUTHORITY), used_at);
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
                .is_none()
        );
        assert!(
            grants
                .authorize(&credential(APP_GRANTS_PER_DEVICE_MAX), Some(AUTHORITY), now)
                .is_some()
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
                .is_none()
        );
        assert!(
            grants
                .authorize(&credential(APP_GRANTS_MAX + 17), Some(AUTHORITY), now)
                .is_some()
        );
    }
}
