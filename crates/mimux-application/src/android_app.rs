//! Builds of Mimux's Android app that this server holds for phones to update themselves from.

pub mod get_android_app_apk;
pub mod get_android_app_release;
pub mod publish_android_app_release;

use std::path::PathBuf;

use mimux_models::android_app::{AndroidAbi, AndroidAppRelease, AndroidVersionCode};

/// Where the server keeps the one release it holds, with its APKs.
pub trait AndroidAppReleaseStore: Send + Sync + 'static {
    /// The release the store holds, or `None` before one was published.
    fn current(
        &self,
    ) -> impl Future<Output = Result<Option<AndroidAppRelease>, AndroidAppReleaseStoreError>> + Send;

    /// Publishes if the release still matches the one the caller checked. Repeating a version
    /// code must preserve its metadata and APK bytes.
    fn replace(
        &self,
        observed: Option<AndroidAppRelease>,
        request: publish_android_app_release::PublishAndroidAppRelease,
    ) -> impl Future<Output = Result<AndroidAppRelease, AndroidAppReleaseStoreError>> + Send;

    /// The file the store keeps the APK of `abi` in, in the release of `version_code`.
    fn apk_file(&self, version_code: AndroidVersionCode, abi: AndroidAbi) -> PathBuf;
}

#[derive(Debug, thiserror::Error)]
pub enum AndroidAppReleaseStoreError {
    #[error("another publisher changed or is changing the Android release, retry publication")]
    ConcurrentPublish,
    #[error("version code {0} already names a different build, rebuild with a higher version code")]
    VersionConflict(AndroidVersionCode),
    #[error("cannot {action} {}: {source}", path.display())]
    Io {
        action: &'static str,
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("the release file {} is unreadable: {reason}", path.display())]
    Corrupt { path: PathBuf, reason: String },
}
