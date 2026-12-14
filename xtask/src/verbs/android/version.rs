//! Android build numbers shared across this box's checkouts.

use std::{
    fmt, fs,
    io::{self, Write as _},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context as _, Result, ensure};
use serde::{Deserialize, de::DeserializeOwned};

/// The Linux release server's data directory, also used when it is offline.
pub(super) fn release_directory() -> Result<PathBuf> {
    let data = std::env::var_os("XDG_DATA_HOME")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|home| home.join(".local/share")))
        .context("cannot locate the Android release directory")?;
    Ok(data.join("mimux/android-app"))
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    match fs::read(path) {
        Ok(json) => serde_json::from_slice(&json)
            .with_context(|| format!("reading {}", path.display()))
            .map(Some),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("reading {}", path.display())),
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq)]
pub(super) struct Version {
    #[serde(alias = "versionCode")]
    pub(super) version_code: VersionCode,
    #[serde(alias = "versionName")]
    pub(super) version_name: String,
}

impl Version {
    pub(super) fn published(directory: &Path) -> Result<Option<Self>> {
        read_json(&directory.join("release.json"))
    }

    pub(super) fn can_replace(&self, other: &Self) -> bool {
        self.version_code > other.version_code || self == other
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd)]
#[serde(try_from = "u32")]
pub(super) struct VersionCode(u32);

impl TryFrom<u32> for VersionCode {
    type Error = anyhow::Error;

    fn try_from(code: u32) -> Result<Self> {
        ensure!(
            (1..=2_100_000_000).contains(&code),
            "invalid Android version code {code}"
        );
        Ok(Self(code))
    }
}

impl fmt::Display for VersionCode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

impl VersionCode {
    // Counting from 2020 leaves room in Android's version range until 2086.
    const EPOCH: Duration = Duration::from_hours(438_288);

    const COUNTER: &str = "version-code";

    pub(super) fn reserved(directory: &Path) -> Result<Option<Self>> {
        read_json(&directory.join(Self::COUNTER))
    }

    /// Reserve before Gradle starts so concurrent builds and failed builds cannot reuse a code.
    pub(super) fn reserve(
        directory: &Path,
        previous: Option<Self>,
        now: SystemTime,
    ) -> Result<Self> {
        fs::create_dir_all(directory)?;
        let lock = fs::File::create(directory.join("version-code.lock"))?;
        lock.try_lock()
            .context("locking the Android build counter")?;
        let reserved = Self::reserved(directory)?;
        let seconds = now
            .duration_since(UNIX_EPOCH + Self::EPOCH)
            .unwrap_or_default()
            .as_secs();
        let next = previous.max(reserved).map_or(1, |code| code.0 + 1);
        let code = Self::try_from(u32::try_from(seconds)?.max(next))?;
        let mut temporary = tempfile::NamedTempFile::new_in(directory)?;
        writeln!(temporary, "{code}")?;
        temporary.persist(directory.join(Self::COUNTER))?;
        Ok(code)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_builds_advance_even_in_the_same_second_or_after_a_clock_regression() {
        let directory = tempfile::tempdir().unwrap();
        let now = UNIX_EPOCH + Duration::from_hours(500_000);
        let reserve = |time| VersionCode::reserve(directory.path(), None, time).unwrap();
        let first = reserve(now);
        let second = reserve(now + Duration::from_secs(2));
        let third = reserve(now + Duration::from_secs(2));
        let fourth = reserve(now - Duration::from_secs(120));

        assert!(first < second && second < third && third < fourth);
    }

    #[test]
    fn a_clean_checkout_builds_above_the_published_and_installed_versions() {
        let directory = tempfile::tempdir().unwrap();
        std::fs::write(
            directory.path().join("release.json"),
            r#"{"version_code":700,"version_name":"0.1.0+abcdef123456","apks":[]}"#,
        )
        .unwrap();
        let published = Version::published(directory.path()).unwrap().unwrap();
        let reserve =
            |previous| VersionCode::reserve(directory.path(), Some(previous), UNIX_EPOCH).unwrap();

        assert_eq!(reserve(published.version_code), VersionCode(701));
        assert_eq!(reserve(VersionCode(800)), VersionCode(801));
    }

    #[test]
    fn a_version_code_must_fit_android_and_cannot_wrap() {
        assert!(serde_json::from_str::<VersionCode>("0").is_err());
        assert!(serde_json::from_str::<VersionCode>("2100000001").is_err());
        let directory = tempfile::tempdir().unwrap();
        assert!(
            VersionCode::reserve(
                directory.path(),
                Some(VersionCode(2_100_000_000)),
                UNIX_EPOCH
            )
            .is_err()
        );
    }
}
