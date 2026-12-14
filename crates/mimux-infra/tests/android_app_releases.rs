#![allow(clippy::unwrap_used, reason = "test setup and assertions")]

use std::{collections::BTreeMap, fs, path::Path};

use mimux_application::android_app::{
    AndroidAppReleaseStore, AndroidAppReleaseStoreError,
    publish_android_app_release::{self, PublishAndroidAppRelease},
};
use mimux_infra::android_app_releases::AndroidAppReleaseDirectory;
use mimux_models::android_app::{AndroidAbi, AndroidVersionCode, AndroidVersionName};

fn build(code: u32, source: &Path) -> PublishAndroidAppRelease {
    PublishAndroidAppRelease {
        version_name: AndroidVersionName::new(format!("1.0+{code}")).unwrap(),
        version_code: AndroidVersionCode::new(code).unwrap(),
        apks: BTreeMap::from([(AndroidAbi::ArmeabiV7a, source.to_owned())]),
    }
}

#[tokio::test]
async fn a_retry_cannot_change_the_bytes_at_an_advertised_url() {
    let root = tempfile::tempdir().unwrap();
    let store = AndroidAppReleaseDirectory::new(root.path().join("releases"));
    let source = root.path().join("app.apk");
    fs::write(&source, b"first").unwrap();
    let held = publish_android_app_release::execute(build(1, &source), &store)
        .await
        .unwrap();
    assert_eq!(
        publish_android_app_release::execute(build(1, &source), &store)
            .await
            .unwrap(),
        held
    );

    fs::write(&source, b"other").unwrap();
    assert!(
        publish_android_app_release::execute(build(1, &source), &store)
            .await
            .is_err()
    );
    fs::write(&source, b"").unwrap();
    assert!(
        publish_android_app_release::execute(build(1, &source), &store)
            .await
            .is_err()
    );

    let file = store.apk_file(held.version_code(), AndroidAbi::ArmeabiV7a);
    assert_eq!(fs::read(file).unwrap(), b"first");
    assert_eq!(store.current().await.unwrap(), Some(held));
}

#[tokio::test]
async fn a_publisher_that_read_an_older_release_cannot_replace_the_winner() {
    let root = tempfile::tempdir().unwrap();
    let store = AndroidAppReleaseDirectory::new(root.path().join("releases"));
    let source = root.path().join("app.apk");
    fs::write(&source, b"winner").unwrap();
    let observed = store.current().await.unwrap();
    let winner = publish_android_app_release::execute(build(3, &source), &store)
        .await
        .unwrap();

    fs::write(&source, b"late").unwrap();
    assert!(matches!(
        store.replace(observed, build(2, &source)).await,
        Err(AndroidAppReleaseStoreError::ConcurrentPublish)
    ));
    let file = store.apk_file(winner.version_code(), AndroidAbi::ArmeabiV7a);
    assert_eq!(fs::read(file).unwrap(), b"winner");
    assert_eq!(store.current().await.unwrap(), Some(winner));
}

#[tokio::test]
async fn a_failed_multi_abi_publish_leaves_the_old_release_and_the_input_files_intact() {
    let root = tempfile::tempdir().unwrap();
    let store = AndroidAppReleaseDirectory::new(root.path().to_owned());
    let source = root.path().join("input.apk");
    fs::write(&source, b"first").unwrap();
    let held = publish_android_app_release::execute(build(1, &source), &store)
        .await
        .unwrap();
    assert_eq!(fs::read(&source).unwrap(), b"first");

    fs::write(&source, b"second").unwrap();
    let mut request = build(2, &source);
    let staged = store.apk_file(request.version_code, AndroidAbi::ArmeabiV7a);
    request
        .apks
        .insert(AndroidAbi::X86, root.path().join("missing.apk"));
    assert!(
        publish_android_app_release::execute(request, &store)
            .await
            .is_err()
    );
    assert!(!staged.exists());
    let file = store.apk_file(held.version_code(), AndroidAbi::ArmeabiV7a);
    assert_eq!(fs::read(&file).unwrap(), b"first");
    assert_eq!(store.current().await.unwrap(), Some(held));

    publish_android_app_release::execute(build(2, &source), &store)
        .await
        .unwrap();
    assert!(!file.exists());
    assert_eq!(fs::read(&source).unwrap(), b"second");
}
