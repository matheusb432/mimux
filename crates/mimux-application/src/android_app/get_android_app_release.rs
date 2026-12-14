use mimux_models::android_app::AndroidAppRelease;

use super::{AndroidAppReleaseStore, AndroidAppReleaseStoreError};

#[derive(Debug)]
pub struct GetAndroidAppRelease;

/// The newest build of the app the server holds, or `None` while it holds none.
#[cqrsy::query]
pub async fn execute(
    _: GetAndroidAppRelease,
    store: &impl AndroidAppReleaseStore,
) -> Result<Option<AndroidAppRelease>, AndroidAppReleaseStoreError> {
    store.current().await
}
