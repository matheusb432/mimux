//! The release build Gradle last wrote in this checkout, and publishing it to this box's server,
//! where phones update themselves from.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use anyhow::{Context as _, Result, bail};
use serde::Deserialize;

use super::{
    source_fingerprint::SourceFingerprint,
    version::{self, Version, VersionCode},
};

/// Where Gradle writes the release APKs and the file that describes them.
const OUTPUT_DIRECTORY: &str = "crates/mimux-android/android/app/build/outputs/apk/release";
const OUTPUT_METADATA_FILE: &str = "output-metadata.json";
/// Bounds the server's run, which copies the APKs into its data directory.
const PUBLISH_TIMEOUT: Duration = Duration::from_secs(120);

pub(super) struct BuildHistory {
    directory: PathBuf,
    cached: Option<BuiltRelease>,
    versions: Vec<Version>,
    reserved: Option<VersionCode>,
}

impl BuildHistory {
    pub(super) fn read(root: &Path, installed: impl IntoIterator<Item = Version>) -> Result<Self> {
        let directory = version::release_directory()?;
        let versions = installed
            .into_iter()
            .chain(Version::published(&directory)?)
            .collect();
        Ok(Self {
            reserved: VersionCode::reserved(&directory)?,
            directory,
            cached: BuiltRelease::last_in(root)?,
            versions,
        })
    }

    pub(super) fn reusable(
        &self,
        fingerprint: &SourceFingerprint,
        abis: &[&str],
    ) -> Option<&BuiltRelease> {
        self.cached.as_ref().filter(|release| {
            release.covers(fingerprint, abis)
                && self
                    .reserved
                    .is_none_or(|code| release.version.version_code >= code)
                && self
                    .versions
                    .iter()
                    .all(|other| release.version.can_replace(other))
        })
    }

    pub(super) fn reserve_code(&self) -> Result<VersionCode> {
        let previous = self
            .versions
            .iter()
            .chain(self.cached.iter().map(|release| &release.version))
            .map(|version| version.version_code)
            .max();
        VersionCode::reserve(&self.directory, previous, SystemTime::now())
    }
}

/// One release build: its version and the APK of each ABI it was built for.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct BuiltRelease {
    pub(super) version: Version,
    /// Each APK by its ABI's name.
    pub(super) apks: BTreeMap<String, PathBuf>,
}

#[derive(Deserialize)]
struct GradleOutputMetadata {
    elements: Vec<GradleOutput>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GradleOutput {
    filters: Vec<GradleOutputFilter>,
    #[serde(flatten)]
    version: Version,
    output_file: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GradleOutputFilter {
    filter_type: String,
    value: String,
}

impl BuiltRelease {
    /// The build Gradle last wrote in the checkout at `root`, or `None` before it wrote one.
    pub(super) fn last_in(root: &Path) -> Result<Option<Self>> {
        let directory = root.join(OUTPUT_DIRECTORY);
        let path = directory.join(OUTPUT_METADATA_FILE);
        match std::fs::read_to_string(&path) {
            Ok(json) => Self::from_output_metadata(&json, &directory)
                .with_context(|| format!("reading {}", path.display()))
                .map(Some),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error).with_context(|| format!("reading {}", path.display())),
        }
    }

    /// Reads Gradle's description of an ABI-split build whose APKs are in `directory`.
    fn from_output_metadata(json: &str, directory: &Path) -> Result<Self> {
        let metadata: GradleOutputMetadata = serde_json::from_str(json)?;
        let mut versions = metadata.elements.iter().map(|output| &output.version);
        let Some(version) = versions.next() else {
            bail!("the build holds no APK");
        };
        if versions.any(|other| other != version) {
            bail!("the build's APKs carry different versions");
        }
        let mut apks = BTreeMap::new();
        for output in &metadata.elements {
            let Some(abi) = output
                .filters
                .iter()
                .find(|filter| filter.filter_type == "ABI")
            else {
                bail!("{} is built for no one ABI", output.output_file);
            };
            apks.insert(abi.value.clone(), directory.join(&output.output_file));
        }
        Ok(Self {
            version: version.clone(),
            apks,
        })
    }

    /// Whether this build is of the sources `fingerprint` names and has an APK for each of `abis`.
    pub(super) fn covers(&self, fingerprint: &SourceFingerprint, abis: &[&str]) -> bool {
        SourceFingerprint::from_version_name(&self.version.version_name).as_ref()
            == Some(fingerprint)
            && abis.iter().all(|abi| self.apks.contains_key(*abi))
            && self.apks.values().all(|path| path.is_file())
    }

    /// Makes this build the one this box's server offers phones, printing the server's report.
    pub(super) async fn publish(&self, root: &Path) -> Result<()> {
        let server = super::server::executable(root)?;
        let mut command = tokio::process::Command::new(&server);
        command
            .current_dir(root)
            .args(["android-app", "publish", "--version-name"])
            .arg(&self.version.version_name)
            .arg("--version-code")
            .arg(self.version.version_code.to_string())
            .kill_on_drop(true);
        for (abi, path) in &self.apks {
            command
                .arg("--apk")
                .arg(format!("{abi}={}", path.display()));
        }
        let output = tokio::time::timeout(PUBLISH_TIMEOUT, command.output())
            .await
            .with_context(|| {
                format!(
                    "{} android-app publish did not finish within {}s",
                    server.display(),
                    PUBLISH_TIMEOUT.as_secs()
                )
            })?
            .with_context(|| format!("{} could not start", server.display()))?;
        if !output.status.success() {
            bail!(
                "{} android-app publish failed: {}",
                server.display(),
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
        for line in String::from_utf8_lossy(&output.stdout).lines() {
            println!("Android app: {line}");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OUTPUT_METADATA: &str = r#"{
  "version": 3,
  "artifactType": {"type": "APK", "kind": "Directory"},
  "applicationId": "com.mimux.android",
  "variantName": "release",
  "elements": [
    {"type": "ONE_OF_MANY", "filters": [{"filterType": "ABI", "value": "armeabi-v7a"}],
     "attributes": [], "versionCode": 29431000, "versionName": "0.1.0+d1e815b52614",
     "outputFile": "app-armeabi-v7a-release.apk"},
    {"type": "ONE_OF_MANY", "filters": [{"filterType": "ABI", "value": "x86"}],
     "attributes": [], "versionCode": 29431000, "versionName": "0.1.0+d1e815b52614",
     "outputFile": "app-x86-release.apk"}
  ],
  "elementType": "File"
}"#;

    #[test]
    fn a_build_reads_from_gradles_description_of_its_apks() {
        let release =
            BuiltRelease::from_output_metadata(OUTPUT_METADATA, Path::new("/out")).unwrap();

        assert_eq!(
            release,
            BuiltRelease {
                version: Version {
                    version_name: "0.1.0+d1e815b52614".to_owned(),
                    version_code: VersionCode::try_from(29_431_000).unwrap(),
                },
                apks: BTreeMap::from([
                    (
                        "armeabi-v7a".to_owned(),
                        PathBuf::from("/out/app-armeabi-v7a-release.apk")
                    ),
                    ("x86".to_owned(), PathBuf::from("/out/app-x86-release.apk")),
                ]),
            }
        );
    }

    fn cached_release(directory: &Path) -> BuiltRelease {
        let release = BuiltRelease::from_output_metadata(OUTPUT_METADATA, directory).unwrap();
        for path in release.apks.values() {
            std::fs::write(path, b"apk").unwrap();
        }
        release
    }

    #[test]
    fn a_build_serves_only_for_its_own_sources_and_abis() {
        let directory = tempfile::tempdir().unwrap();
        let release = cached_release(directory.path());
        let built = SourceFingerprint::from_version_name("0.1.0+d1e815b52614").unwrap();
        let other = SourceFingerprint::from_version_name("0.1.0+000000000000").unwrap();

        assert!(release.covers(&built, &["armeabi-v7a"]));
        assert!(release.covers(&built, &["armeabi-v7a", "x86"]));
        assert!(!release.covers(&built, &["x86_64"]));
        assert!(!release.covers(&other, &["armeabi-v7a"]));
        std::fs::remove_file(&release.apks["armeabi-v7a"]).unwrap();
        assert!(!release.covers(&built, &["armeabi-v7a"]));
    }

    #[test]
    fn a_cached_build_must_cover_the_versions_seen_on_this_box_and_attached_phones() {
        let directory = tempfile::tempdir().unwrap();
        let release = cached_release(directory.path());
        let built = SourceFingerprint::from_version_name(&release.version.version_name).unwrap();
        let mut history = BuildHistory {
            directory: directory.path().to_owned(),
            versions: vec![release.version.clone()],
            cached: Some(release),
            reserved: None,
        };
        let reusable =
            |history: &BuildHistory| history.reusable(&built, &["armeabi-v7a"]).is_some();

        assert!(reusable(&history));
        history.versions[0].version_name = "0.1.0+000000000000".to_owned();
        assert!(!reusable(&history));
        history.versions[0].version_code = VersionCode::try_from(29_431_001).unwrap();
        assert!(!reusable(&history));
        history.versions[0].version_code = VersionCode::try_from(29_430_999).unwrap();
        assert!(reusable(&history));
        history.reserved = Some(VersionCode::try_from(29_431_001).unwrap());
        assert!(!reusable(&history));
    }

    #[test]
    fn apks_of_different_versions_are_no_one_build() {
        let mixed = OUTPUT_METADATA.replacen("29431000", "29431001", 1);

        assert!(BuiltRelease::from_output_metadata(&mixed, Path::new("/out")).is_err());
    }
}
