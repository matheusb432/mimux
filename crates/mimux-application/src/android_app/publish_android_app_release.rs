use std::{collections::BTreeMap, path::PathBuf};

use mimux_models::android_app::{
    AndroidAbi, AndroidAppRelease, AndroidVersionCode, AndroidVersionName,
};

use super::{AndroidAppReleaseStore, AndroidAppReleaseStoreError};

#[derive(Debug)]
pub struct PublishAndroidAppRelease {
    pub version_name: AndroidVersionName,
    pub version_code: AndroidVersionCode,
    /// The APK file built for each ABI.
    pub apks: BTreeMap<AndroidAbi, PathBuf>,
}

#[derive(Debug, thiserror::Error)]
pub enum PublishAndroidAppReleaseError {
    #[error("a release holds at least one APK")]
    NoApks,
    #[error(
        "this server holds a newer build, {} ({}), than {offered}",
        held.version_name(),
        held.version_code()
    )]
    Older {
        held: Box<AndroidAppRelease>,
        offered: AndroidVersionCode,
    },
    #[error(transparent)]
    Store(#[from] AndroidAppReleaseStoreError),
}

/// Makes the request's build the one the server offers phones, in place of an older one or of the
/// same build published again. Refuses a build older than the one it holds, which phones that took
/// that one would not take.
#[cqrsy::command]
pub async fn execute(
    request: PublishAndroidAppRelease,
    store: &impl AndroidAppReleaseStore,
) -> Result<AndroidAppRelease, PublishAndroidAppReleaseError> {
    if request.apks.is_empty() {
        return Err(PublishAndroidAppReleaseError::NoApks);
    }
    let observed = store.current().await?;
    if let Some(held) = &observed
        && held.version_code() > request.version_code
    {
        return Err(PublishAndroidAppReleaseError::Older {
            held: Box::new(held.clone()),
            offered: request.version_code,
        });
    }
    Ok(store.replace(observed, request).await?)
}

#[cfg(test)]
mod tests {
    use std::{future::ready, sync::Mutex};

    use mimux_models::android_app::AndroidApkSize;

    use super::*;
    use crate::android_app::publish_android_app_release;

    /// Holds the release it was last given, each APK one byte long.
    #[derive(Default)]
    struct StandInStore(Mutex<Option<AndroidAppRelease>>);

    impl AndroidAppReleaseStore for StandInStore {
        fn current(
            &self,
        ) -> impl Future<Output = Result<Option<AndroidAppRelease>, AndroidAppReleaseStoreError>> + Send
        {
            ready(Ok(self.0.lock().unwrap().clone()))
        }

        fn replace(
            &self,
            observed: Option<AndroidAppRelease>,
            request: PublishAndroidAppRelease,
        ) -> impl Future<Output = Result<AndroidAppRelease, AndroidAppReleaseStoreError>> + Send
        {
            let mut held = self.0.lock().unwrap();
            if *held != observed {
                return ready(Err(AndroidAppReleaseStoreError::ConcurrentPublish));
            }
            let apks = request
                .apks
                .into_keys()
                .map(|abi| (abi, AndroidApkSize::new(1).unwrap()))
                .collect();
            let release =
                AndroidAppRelease::new(request.version_name, request.version_code, apks).unwrap();
            *held = Some(release.clone());
            ready(Ok(release))
        }

        fn apk_file(&self, _: AndroidVersionCode, _: AndroidAbi) -> PathBuf {
            PathBuf::new()
        }
    }

    fn request(version_code: u32) -> PublishAndroidAppRelease {
        PublishAndroidAppRelease {
            version_name: AndroidVersionName::new(format!("0.1.0+{version_code}")).unwrap(),
            version_code: AndroidVersionCode::new(version_code).unwrap(),
            apks: BTreeMap::from([(AndroidAbi::ArmeabiV7a, PathBuf::from("app.apk"))]),
        }
    }

    async fn held_code(store: &StandInStore) -> Option<u32> {
        store
            .current()
            .await
            .unwrap()
            .map(|release| release.version_code().get())
    }

    #[tokio::test]
    async fn a_newer_or_the_same_build_replaces_the_one_held() {
        let store = StandInStore::default();

        publish_android_app_release::execute(request(5), &store)
            .await
            .unwrap();
        assert_eq!(held_code(&store).await, Some(5));
        publish_android_app_release::execute(request(5), &store)
            .await
            .unwrap();
        publish_android_app_release::execute(request(9), &store)
            .await
            .unwrap();
        assert_eq!(held_code(&store).await, Some(9));
    }

    #[tokio::test]
    async fn an_older_build_leaves_the_one_held() {
        let store = StandInStore::default();
        publish_android_app_release::execute(request(9), &store)
            .await
            .unwrap();

        let refused = publish_android_app_release::execute(request(5), &store)
            .await
            .unwrap_err();

        assert!(
            matches!(refused, PublishAndroidAppReleaseError::Older { ref held, .. }
                if held.version_code().get() == 9),
            "{refused}"
        );
        assert_eq!(held_code(&store).await, Some(9));
    }

    #[tokio::test]
    async fn a_build_without_apks_is_refused() {
        let store = StandInStore::default();
        let mut empty = request(5);
        empty.apks.clear();

        assert!(matches!(
            publish_android_app_release::execute(empty, &store).await,
            Err(PublishAndroidAppReleaseError::NoApks)
        ));
        assert_eq!(held_code(&store).await, None);
    }
}
