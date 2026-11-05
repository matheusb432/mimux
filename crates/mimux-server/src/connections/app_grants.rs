//! Grants that let a sandboxed frame reach one local app, apart from preview grants because an
//! app page stays open while the user works in it.

use std::{collections::VecDeque, time::Instant};

use mimux_infra::connections::credential_hash;
use mimux_models::{
    apps::{APP_GRANT_IDLE_LIFETIME, APP_GRANT_LIFETIME_MAX, AppId, AppPath},
    connections::{ConnectionCredential, ConnectionOrigin},
};

use super::ConnectionAccess;

const APP_GRANTS_MAX: usize = 128;
const APP_GRANTS_PER_DEVICE_MAX: usize = 16;

/// What one grant authorizes.
#[derive(Clone)]
pub(crate) struct AppGrantAccess {
    pub(crate) app: AppId,
    /// The project the app was opened for, sent to it on every request.
    pub(crate) project_path: Option<AppPath>,
    pub(crate) connection: ConnectionAccess,
}

struct AppGrant {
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
}

/// The live grants, oldest issued first.
#[derive(Default)]
pub(super) struct AppGrants {
    grants: VecDeque<AppGrant>,
}

impl AppGrants {
    pub(super) fn insert(
        &mut self,
        credential: &ConnectionCredential,
        origin: ConnectionOrigin,
        access: AppGrantAccess,
        now: Instant,
    ) {
        self.prune(now);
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
            hash: credential_hash(credential),
            origin,
            issued_at: now,
            used_at: now,
            access,
        });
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
    use std::time::Duration;

    use mimux_models::connections::PairedDeviceId;

    use super::*;
    use crate::connections::ConnectionCancellation;

    const AUTHORITY: &str = "phone.example";

    fn origin() -> ConnectionOrigin {
        ConnectionOrigin::parse(&format!("https://{AUTHORITY}")).unwrap()
    }

    fn access(
        device: Option<PairedDeviceId>,
        cancellation: ConnectionCancellation,
    ) -> AppGrantAccess {
        AppGrantAccess {
            app: AppId::try_new("heron".to_owned()).unwrap(),
            project_path: Some(AppPath::normalize("/home/ana/games").unwrap()),
            connection: ConnectionAccess {
                device,
                cancellation,
            },
        }
    }

    fn credential(index: usize) -> ConnectionCredential {
        ConnectionCredential::from_bytes([u8::try_from(index).unwrap(); 32])
    }

    #[test]
    fn grants_bind_their_authority_project_and_connection() {
        let cancellation = ConnectionCancellation::default();
        let now = Instant::now();
        let mut grants = AppGrants::default();
        grants.insert(
            &credential(1),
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
        grants.insert(
            &credential(1),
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

        grants.insert(
            &credential(2),
            origin(),
            access(None, ConnectionCancellation::default()),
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
    fn limits_evict_the_oldest_grants_per_device_and_overall() {
        let now = Instant::now();
        let mut grants = AppGrants::default();
        for index in 0..=APP_GRANTS_PER_DEVICE_MAX {
            grants.insert(
                &credential(index),
                origin(),
                access(None, ConnectionCancellation::default()),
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
            let device = PairedDeviceId::from_credential(&credential(index));
            grants.insert(
                &credential(index),
                origin(),
                access(Some(device), ConnectionCancellation::default()),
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
