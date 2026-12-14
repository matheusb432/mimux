use std::path::PathBuf;

use mimux_models::android_app::{AndroidAbi, AndroidApkSize, AndroidVersionCode};

use super::{AndroidAppReleaseStore, AndroidAppReleaseStoreError};

#[derive(Debug)]
pub struct GetAndroidAppApk {
    pub version_code: AndroidVersionCode,
    pub abi: AndroidAbi,
}

/// Where the store keeps one APK and its length.
#[derive(Debug, Eq, PartialEq)]
pub struct AndroidAppApk {
    pub file: PathBuf,
    pub size: AndroidApkSize,
}

/// The APK built for the request's ABI in the release of its version code, or `None` when the
/// server holds no such APK, such as once a newer release replaced that one.
#[cqrsy::query]
pub async fn execute(
    request: GetAndroidAppApk,
    store: &impl AndroidAppReleaseStore,
) -> Result<Option<AndroidAppApk>, AndroidAppReleaseStoreError> {
    let Some(release) = store.current().await? else {
        return Ok(None);
    };
    if release.version_code() != request.version_code {
        return Ok(None);
    }
    Ok(release.apk(request.abi).map(|size| AndroidAppApk {
        file: store.apk_file(request.version_code, request.abi),
        size,
    }))
}
