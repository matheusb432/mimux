use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

use mimux_application::files::open_file_preview::FilePreviewScope;
use mimux_infra::connections::credential_hash;
use mimux_models::connections::{ConnectionCredential, ConnectionOrigin};

use super::ConnectionAccess;

const PREVIEW_GRANT_DURATION: Duration = Duration::from_mins(30);
const PREVIEW_GRANTS_MAX: usize = 128;
const PREVIEW_GRANTS_PER_DEVICE_MAX: usize = 16;

#[derive(Clone)]
pub(crate) struct FilePreviewAccess {
    pub(crate) scope: FilePreviewScope,
    /// The page another computer served that mounted the preview, which may embed it.
    pub(crate) embedding_page: Option<ConnectionOrigin>,
    pub(super) connection: ConnectionAccess,
}

struct FilePreviewGrant {
    hash: [u8; 32],
    origin: ConnectionOrigin,
    expires_at: Instant,
    access: FilePreviewAccess,
}

#[derive(Default)]
pub(super) struct FilePreviewGrants {
    grants: VecDeque<FilePreviewGrant>,
}

impl FilePreviewGrants {
    pub(super) fn insert(
        &mut self,
        credential: &ConnectionCredential,
        origin: ConnectionOrigin,
        access: FilePreviewAccess,
        now: Instant,
    ) {
        self.prune(now);
        let device = &access.connection.device;
        if self
            .grants
            .iter()
            .filter(|grant| &grant.access.connection.device == device)
            .count()
            >= PREVIEW_GRANTS_PER_DEVICE_MAX
            && let Some(index) = self
                .grants
                .iter()
                .position(|grant| &grant.access.connection.device == device)
        {
            self.grants.remove(index);
        }
        if self.grants.len() >= PREVIEW_GRANTS_MAX {
            self.grants.pop_front();
        }
        self.grants.push_back(FilePreviewGrant {
            hash: credential_hash(credential),
            origin,
            expires_at: now + PREVIEW_GRANT_DURATION,
            access,
        });
    }

    pub(super) fn authorize(
        &mut self,
        credential: &ConnectionCredential,
        authority: Option<&str>,
        now: Instant,
    ) -> Option<FilePreviewAccess> {
        self.prune(now);
        let hash = credential_hash(credential);
        self.grants
            .iter()
            .find(|grant| grant.hash == hash && Some(grant.origin.authority()) == authority)
            .map(|grant| grant.access.clone())
    }

    fn prune(&mut self, now: Instant) {
        self.grants.retain(|grant| {
            grant.expires_at > now && !grant.access.connection.cancellation.is_cancelled()
        });
    }
}

#[cfg(test)]
mod tests {
    use mimux_application::files::{open_file_preview, read_file::ReadFile};
    use mimux_infra::fs::LocalFileSystem;
    use mimux_models::connections::{AuthenticatedDevice, ConnectionLabel, PairedDeviceId};

    use super::*;
    use crate::connections::ConnectionCancellation;

    fn scope() -> (tempfile::TempDir, FilePreviewScope) {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("index.html");
        std::fs::write(&path, "<h1>Index</h1>").unwrap();
        let scope = open_file_preview::execute(
            ReadFile::whole(
                mimux_models::files::AbsoluteFilePath::try_new(path.to_str().unwrap().to_owned())
                    .unwrap(),
            ),
            &LocalFileSystem,
        )
        .unwrap();
        (directory, scope)
    }

    #[test]
    fn grants_bind_origin_expire_and_follow_connection_revocation() {
        let (_directory, scope) = scope();
        let credential = ConnectionCredential::from_bytes([1; 32]);
        let cancellation = ConnectionCancellation::default();
        let access = FilePreviewAccess {
            scope,
            embedding_page: None,
            connection: ConnectionAccess {
                device: None,
                lock: crate::connections::AccessLock::NotRequired { cleared_at: None },
                cancellation: cancellation.clone(),
            },
        };
        let origin = ConnectionOrigin::parse("https://phone.example").unwrap();
        let now = Instant::now();
        let mut grants = FilePreviewGrants::default();
        grants.insert(&credential, origin.clone(), access.clone(), now);
        assert!(
            grants
                .authorize(&credential, Some("phone.example"), now)
                .is_some()
        );
        assert!(
            grants
                .authorize(&credential, Some("other.example"), now)
                .is_none()
        );
        assert!(
            grants
                .authorize(
                    &credential,
                    Some("phone.example"),
                    now + PREVIEW_GRANT_DURATION
                )
                .is_none()
        );
        grants.insert(&credential, origin, access, now);
        cancellation.device.cancel();
        assert!(
            grants
                .authorize(&credential, Some("phone.example"), now)
                .is_none()
        );
    }

    #[test]
    fn grant_limits_evict_oldest_previews_per_device_and_globally() {
        let (_directory, scope) = scope();
        let origin = ConnectionOrigin::parse("https://phone.example").unwrap();
        let now = Instant::now();
        let mut grants = FilePreviewGrants::default();
        let access = |device: Option<PairedDeviceId>| FilePreviewAccess {
            scope: scope.clone(),
            embedding_page: None,
            connection: ConnectionAccess {
                device: device.map(|id| AuthenticatedDevice {
                    id,
                    label: ConnectionLabel::parse("phone".to_owned()).unwrap(),
                }),
                lock: crate::connections::AccessLock::NotRequired { cleared_at: None },
                cancellation: ConnectionCancellation::default(),
            },
        };
        for index in 0..=PREVIEW_GRANTS_PER_DEVICE_MAX {
            let credential = ConnectionCredential::from_bytes([u8::try_from(index).unwrap(); 32]);
            grants.insert(&credential, origin.clone(), access(None), now);
        }
        assert!(
            grants
                .authorize(
                    &ConnectionCredential::from_bytes([0; 32]),
                    Some("phone.example"),
                    now
                )
                .is_none()
        );
        assert!(
            grants
                .authorize(
                    &ConnectionCredential::from_bytes([16; 32]),
                    Some("phone.example"),
                    now
                )
                .is_some()
        );
        for index in 17..=PREVIEW_GRANTS_MAX + 17 {
            let credential = ConnectionCredential::from_bytes([u8::try_from(index).unwrap(); 32]);
            let device = PairedDeviceId::from_credential(&credential);
            grants.insert(&credential, origin.clone(), access(Some(device)), now);
        }
        assert!(
            grants
                .authorize(
                    &ConnectionCredential::from_bytes([17; 32]),
                    Some("phone.example"),
                    now
                )
                .is_none()
        );
        assert!(
            grants
                .authorize(
                    &ConnectionCredential::from_bytes([145; 32]),
                    Some("phone.example"),
                    now
                )
                .is_some()
        );
    }
}
