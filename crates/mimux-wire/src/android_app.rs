//! The JSON a server answers with for the newest build of Mimux's Android app it holds, and the
//! paths of that answer and of each APK.
//!
//! The decoder ignores keys it does not know, so a newer server's additions leave an older app
//! working, and refuses values that break the release's rules.

use std::collections::BTreeMap;

use mimux_models::android_app::{
    AndroidAbi, AndroidApkSize, AndroidAppRelease, AndroidVersionCode, AndroidVersionName,
};
use serde::{Deserialize, Serialize};

/// Answers `GET` with the newest release the server holds, or 404 while it holds none.
pub const RELEASE_PATH: &str = "/android-app/release";
/// Answers `GET` with one APK of the release whose version code the path names.
pub const APK_ROUTE: &str = "/android-app/releases/{version_code}/{abi}";
const APK_PREFIX: &str = "/android-app/releases/";
/// The media type of an APK.
pub const APK_CONTENT_TYPE: &str = "application/vnd.android.package-archive";

/// The path of the APK built for `abi` in the release of `version_code`.
#[must_use]
pub fn apk_path(version_code: AndroidVersionCode, abi: AndroidAbi) -> String {
    format!("{APK_PREFIX}{version_code}/{abi}")
}

#[derive(Debug, thiserror::Error)]
pub enum AndroidAppReleaseJsonError {
    #[error("the release is not the server's JSON: {0}")]
    Syntax(#[source] serde_json::Error),
    #[error("the release has an invalid `{0}`")]
    Invalid(&'static str),
}

#[derive(Deserialize, Serialize)]
struct RawRelease {
    version_name: String,
    version_code: u32,
    apks: Vec<RawApk>,
}

#[derive(Deserialize, Serialize)]
struct RawApk {
    abi: String,
    size: u64,
}

pub fn android_app_release_to_json(
    release: &AndroidAppRelease,
) -> Result<String, serde_json::Error> {
    let raw = RawRelease {
        version_name: release.version_name().as_str().to_owned(),
        version_code: release.version_code().get(),
        apks: release
            .apks()
            .map(|(abi, size)| RawApk {
                abi: abi.as_str().to_owned(),
                size: size.bytes(),
            })
            .collect(),
    };
    serde_json::to_string(&raw)
}

pub fn android_app_release_from_json(
    json: &[u8],
) -> Result<AndroidAppRelease, AndroidAppReleaseJsonError> {
    let raw: RawRelease =
        serde_json::from_slice(json).map_err(AndroidAppReleaseJsonError::Syntax)?;
    let mut apks = BTreeMap::new();
    for apk in raw.apks {
        let abi = apk
            .abi
            .parse()
            .map_err(|_| AndroidAppReleaseJsonError::Invalid("abi"))?;
        let size = AndroidApkSize::new(apk.size)
            .map_err(|_| AndroidAppReleaseJsonError::Invalid("size"))?;
        if apks.insert(abi, size).is_some() {
            return Err(AndroidAppReleaseJsonError::Invalid("apks"));
        }
    }
    AndroidAppRelease::new(
        AndroidVersionName::new(raw.version_name)
            .map_err(|_| AndroidAppReleaseJsonError::Invalid("version_name"))?,
        AndroidVersionCode::new(raw.version_code)
            .map_err(|_| AndroidAppReleaseJsonError::Invalid("version_code"))?,
        apks,
    )
    .map_err(|_| AndroidAppReleaseJsonError::Invalid("apks"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release() -> AndroidAppRelease {
        AndroidAppRelease::new(
            AndroidVersionName::new("0.1.0+d1e815b52614".to_owned()).unwrap(),
            AndroidVersionCode::new(29_431_000).unwrap(),
            BTreeMap::from([
                (
                    AndroidAbi::ArmeabiV7a,
                    AndroidApkSize::new(14_286_165).unwrap(),
                ),
                (AndroidAbi::X86_64, AndroidApkSize::new(15_000_000).unwrap()),
            ]),
        )
        .unwrap()
    }

    #[test]
    fn a_release_reads_back_from_its_json() {
        let json = android_app_release_to_json(&release()).unwrap();

        assert_eq!(
            android_app_release_from_json(json.as_bytes()).unwrap(),
            release()
        );
    }

    #[test]
    fn the_json_names_each_field_as_the_app_reads_it() {
        let json = r#"{"version_name":"0.1.0+d1e815b52614","version_code":29431000,
            "apks":[{"abi":"x86_64","size":15000000},{"abi":"armeabi-v7a","size":14286165}],
            "added_later":true}"#;

        assert_eq!(
            android_app_release_from_json(json.as_bytes()).unwrap(),
            release()
        );
    }

    #[test]
    fn a_release_breaking_its_rules_is_refused_by_field() {
        for (json, field) in [
            (
                r#"{"version_name":"1","version_code":0,"apks":[{"abi":"x86","size":1}]}"#,
                "version_code",
            ),
            (
                r#"{"version_name":"","version_code":1,"apks":[{"abi":"x86","size":1}]}"#,
                "version_name",
            ),
            (r#"{"version_name":"1","version_code":1,"apks":[]}"#, "apks"),
            (
                r#"{"version_name":"1","version_code":1,"apks":[{"abi":"x86","size":1},{"abi":"x86","size":2}]}"#,
                "apks",
            ),
            (
                r#"{"version_name":"1","version_code":1,"apks":[{"abi":"mips","size":1}]}"#,
                "abi",
            ),
            (
                r#"{"version_name":"1","version_code":1,"apks":[{"abi":"x86","size":0}]}"#,
                "size",
            ),
        ] {
            let error = android_app_release_from_json(json.as_bytes()).unwrap_err();
            assert!(
                matches!(error, AndroidAppReleaseJsonError::Invalid(invalid) if invalid == field),
                "{json}: {error}"
            );
        }
    }

    #[test]
    fn an_apk_path_names_its_release_and_abi() {
        assert_eq!(
            apk_path(
                AndroidVersionCode::new(29_431_000).unwrap(),
                AndroidAbi::ArmeabiV7a
            ),
            "/android-app/releases/29431000/armeabi-v7a"
        );
    }
}
