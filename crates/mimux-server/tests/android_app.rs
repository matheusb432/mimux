#![allow(clippy::unwrap_used, reason = "test setup and assertions")]

//! Publishes builds of the Android app with `mimux-dev android-app publish` and reads them back
//! as a phone does, without a credential.

use std::{collections::BTreeMap, path::Path, process::Output};

use mimux_models::android_app::{
    AndroidAbi, AndroidApkSize, AndroidAppRelease, AndroidVersionCode, AndroidVersionName,
};
use mimux_wire::android_app::{RELEASE_PATH, android_app_release_from_json, apk_path};
use reqwest::{StatusCode, header};

use crate::support;

fn publish(root: &Path, version_code: u32, apks: &[(AndroidAbi, &Path)]) -> Output {
    let mut command = support::server_command(root, &[]);
    command.args([
        "--hermetic",
        "android-app",
        "publish",
        "--version-name",
        &format!("0.1.0+{version_code}"),
        "--version-code",
        &version_code.to_string(),
    ]);
    for (abi, path) in apks {
        command
            .arg("--apk")
            .arg(format!("{abi}={}", path.display()));
    }
    command.output().unwrap()
}

fn release(version_code: u32, apks: &[(AndroidAbi, u64)]) -> AndroidAppRelease {
    AndroidAppRelease::new(
        AndroidVersionName::new(format!("0.1.0+{version_code}")).unwrap(),
        AndroidVersionCode::new(version_code).unwrap(),
        apks.iter()
            .map(|(abi, size)| (*abi, AndroidApkSize::new(*size).unwrap()))
            .collect::<BTreeMap<_, _>>(),
    )
    .unwrap()
}

fn apk_url(origin: &str, version_code: u32, abi: AndroidAbi) -> String {
    format!(
        "{origin}{}",
        apk_path(AndroidVersionCode::new(version_code).unwrap(), abi)
    )
}

#[tokio::test]
async fn a_phone_reads_the_newest_published_build_and_its_apks_without_a_credential() {
    let root = tempfile::tempdir().unwrap();
    support::migrate_data_home(&root.path().join(".run/dev-state/data"));
    let server = support::spawn_on_free_port(|port| {
        support::server_command(root.path(), &[])
            .args(["--hermetic", "--port", &port.to_string()])
            .args(support::WEBTRANSPORT_PORT_EPHEMERAL_ARGS)
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap()
    });
    let origin = format!("http://127.0.0.1:{}", server.port());
    let client = reqwest::Client::new();
    let get = |url: String| client.get(url).send();

    let before = get(format!("{origin}{RELEASE_PATH}")).await.unwrap();
    assert_eq!(before.status(), StatusCode::NOT_FOUND);
    assert_eq!(before.headers()[header::CACHE_CONTROL], "no-store");

    let builds = tempfile::tempdir().unwrap();
    let arm = builds.path().join("app-armeabi-v7a-release.apk");
    let x86_64 = builds.path().join("app-x86_64-release.apk");
    std::fs::write(&arm, b"the 32-bit ARM build").unwrap();
    std::fs::write(&x86_64, b"the x86_64 build").unwrap();
    let published = publish(
        root.path(),
        100,
        &[
            (AndroidAbi::ArmeabiV7a, &arm),
            (AndroidAbi::X86_64, &x86_64),
        ],
    );
    assert!(published.status.success(), "{published:?}");

    let answer = get(format!("{origin}{RELEASE_PATH}")).await.unwrap();
    assert_eq!(answer.status(), StatusCode::OK);
    assert_eq!(
        android_app_release_from_json(&answer.bytes().await.unwrap()).unwrap(),
        release(
            100,
            &[(AndroidAbi::ArmeabiV7a, 20), (AndroidAbi::X86_64, 16)]
        )
    );
    let head = client
        .head(apk_url(&origin, 100, AndroidAbi::ArmeabiV7a))
        .send()
        .await
        .unwrap();
    assert_eq!(head.status(), StatusCode::OK);
    assert_eq!(head.headers()[header::CONTENT_LENGTH], "20");
    let apk = get(apk_url(&origin, 100, AndroidAbi::ArmeabiV7a))
        .await
        .unwrap();
    assert_eq!(apk.status(), StatusCode::OK);
    assert_eq!(
        apk.headers()[header::CONTENT_TYPE],
        "application/vnd.android.package-archive"
    );
    assert_eq!(apk.bytes().await.unwrap().as_ref(), b"the 32-bit ARM build");
    for missing in [
        apk_url(&origin, 100, AndroidAbi::X86),
        apk_url(&origin, 99, AndroidAbi::ArmeabiV7a),
        format!("{origin}/android-app/releases/100/mips"),
    ] {
        assert_eq!(
            get(missing.clone()).await.unwrap().status(),
            StatusCode::NOT_FOUND,
            "{missing}"
        );
    }

    let older = publish(root.path(), 99, &[(AndroidAbi::ArmeabiV7a, &arm)]);
    assert!(!older.status.success(), "{older:?}");
    assert!(
        String::from_utf8_lossy(&older.stderr).contains("newer build"),
        "{older:?}"
    );

    std::fs::write(&arm, b"a newer 32-bit ARM build").unwrap();
    let newer = publish(root.path(), 101, &[(AndroidAbi::ArmeabiV7a, &arm)]);
    assert!(newer.status.success(), "{newer:?}");
    let answer = get(format!("{origin}{RELEASE_PATH}")).await.unwrap();
    assert_eq!(
        android_app_release_from_json(&answer.bytes().await.unwrap()).unwrap(),
        release(101, &[(AndroidAbi::ArmeabiV7a, 24)])
    );
    assert_eq!(
        get(apk_url(&origin, 100, AndroidAbi::ArmeabiV7a))
            .await
            .unwrap()
            .status(),
        StatusCode::NOT_FOUND,
        "the replaced build's APK is gone"
    );
    let apk = get(apk_url(&origin, 101, AndroidAbi::ArmeabiV7a))
        .await
        .unwrap();
    assert_eq!(
        apk.bytes().await.unwrap().as_ref(),
        b"a newer 32-bit ARM build"
    );
}
