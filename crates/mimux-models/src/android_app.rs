//! Builds of Mimux's Android app that a server holds for phones to update themselves from.

use std::{collections::BTreeMap, fmt, num::NonZeroU64, str::FromStr};

/// The instruction sets the app builds for, by the names Android and its build tools give them.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum AndroidAbi {
    ArmeabiV7a,
    Arm64V8a,
    X86,
    X86_64,
}

impl AndroidAbi {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ArmeabiV7a => "armeabi-v7a",
            Self::Arm64V8a => "arm64-v8a",
            Self::X86 => "x86",
            Self::X86_64 => "x86_64",
        }
    }
}

impl FromStr for AndroidAbi {
    type Err = AndroidAppReleaseError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        [Self::ArmeabiV7a, Self::Arm64V8a, Self::X86, Self::X86_64]
            .into_iter()
            .find(|abi| abi.as_str() == value)
            .ok_or(AndroidAppReleaseError::Abi)
    }
}

impl fmt::Display for AndroidAbi {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// The number Android compares to tell a newer build from an older one: positive and at most
/// [`Self::MAX`], as Google Play and the build tools accept.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct AndroidVersionCode(u32);

impl AndroidVersionCode {
    pub const MAX: u32 = 2_100_000_000;

    pub fn new(value: u32) -> Result<Self, AndroidAppReleaseError> {
        if value == 0 || value > Self::MAX {
            return Err(AndroidAppReleaseError::VersionCode);
        }
        Ok(Self(value))
    }

    #[must_use]
    pub const fn get(self) -> u32 {
        self.0
    }
}

impl fmt::Display for AndroidVersionCode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

/// The version a person reads, such as `0.1.0+d1e815b52614`: one line of printable text.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct AndroidVersionName(String);

impl AndroidVersionName {
    pub const LENGTH_MAX: usize = 128;

    pub fn new(value: String) -> Result<Self, AndroidAppReleaseError> {
        if value.is_empty() || value.len() > Self::LENGTH_MAX || value.chars().any(char::is_control)
        {
            return Err(AndroidAppReleaseError::VersionName);
        }
        Ok(Self(value))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for AndroidVersionName {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// An APK's length in bytes.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct AndroidApkSize(NonZeroU64);

impl AndroidApkSize {
    pub fn new(bytes: u64) -> Result<Self, AndroidAppReleaseError> {
        NonZeroU64::new(bytes)
            .map(Self)
            .ok_or(AndroidAppReleaseError::ApkSize)
    }

    #[must_use]
    pub const fn bytes(self) -> u64 {
        self.0.get()
    }
}

/// One build of the app: its version and the APK of each ABI it was built for, at least one.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AndroidAppRelease {
    version_name: AndroidVersionName,
    version_code: AndroidVersionCode,
    apks: BTreeMap<AndroidAbi, AndroidApkSize>,
}

impl AndroidAppRelease {
    pub fn new(
        version_name: AndroidVersionName,
        version_code: AndroidVersionCode,
        apks: BTreeMap<AndroidAbi, AndroidApkSize>,
    ) -> Result<Self, AndroidAppReleaseError> {
        if apks.is_empty() {
            return Err(AndroidAppReleaseError::NoApks);
        }
        Ok(Self {
            version_name,
            version_code,
            apks,
        })
    }

    #[must_use]
    pub const fn version_name(&self) -> &AndroidVersionName {
        &self.version_name
    }

    #[must_use]
    pub const fn version_code(&self) -> AndroidVersionCode {
        self.version_code
    }

    /// The release's APKs by ABI, in the ABIs' order.
    pub fn apks(&self) -> impl Iterator<Item = (AndroidAbi, AndroidApkSize)> + '_ {
        self.apks.iter().map(|(abi, size)| (*abi, *size))
    }

    /// The size of the APK built for `abi`, or `None` when the release has none for it.
    #[must_use]
    pub fn apk(&self, abi: AndroidAbi) -> Option<AndroidApkSize> {
        self.apks.get(&abi).copied()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum AndroidAppReleaseError {
    #[error("the ABI is none of armeabi-v7a, arm64-v8a, x86 and x86_64")]
    Abi,
    #[error("an Android version code is a number from 1 to {max}", max = AndroidVersionCode::MAX)]
    VersionCode,
    #[error(
        "an Android version name is one line of at most {max} bytes",
        max = AndroidVersionName::LENGTH_MAX
    )]
    VersionName,
    #[error("an APK holds at least one byte")]
    ApkSize,
    #[error("a release holds at least one APK")]
    NoApks,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_abi_reads_back_from_the_name_android_gives_it() {
        for abi in [
            AndroidAbi::ArmeabiV7a,
            AndroidAbi::Arm64V8a,
            AndroidAbi::X86,
            AndroidAbi::X86_64,
        ] {
            assert_eq!(abi.as_str().parse(), Ok(abi));
        }
        assert_eq!(
            "mips".parse::<AndroidAbi>(),
            Err(AndroidAppReleaseError::Abi)
        );
    }

    #[test]
    fn a_version_code_is_positive_and_at_most_the_limit_android_accepts() {
        assert!(AndroidVersionCode::new(1).is_ok());
        assert!(AndroidVersionCode::new(AndroidVersionCode::MAX).is_ok());
        assert_eq!(
            AndroidVersionCode::new(0),
            Err(AndroidAppReleaseError::VersionCode)
        );
        assert_eq!(
            AndroidVersionCode::new(AndroidVersionCode::MAX + 1),
            Err(AndroidAppReleaseError::VersionCode)
        );
    }

    #[test]
    fn a_version_name_is_one_short_line() {
        assert!(AndroidVersionName::new("0.1.0+d1e815b52614".to_owned()).is_ok());
        for refused in [
            String::new(),
            "0.1.0\n+other".to_owned(),
            "9".repeat(AndroidVersionName::LENGTH_MAX + 1),
        ] {
            assert_eq!(
                AndroidVersionName::new(refused),
                Err(AndroidAppReleaseError::VersionName)
            );
        }
    }

    #[test]
    fn a_release_holds_an_apk_for_at_least_one_abi() {
        let name = AndroidVersionName::new("0.1.0".to_owned()).unwrap();
        let code = AndroidVersionCode::new(7).unwrap();
        assert_eq!(
            AndroidAppRelease::new(name.clone(), code, BTreeMap::new()),
            Err(AndroidAppReleaseError::NoApks)
        );

        let size = AndroidApkSize::new(10).unwrap();
        let release =
            AndroidAppRelease::new(name, code, BTreeMap::from([(AndroidAbi::X86, size)])).unwrap();
        assert_eq!(release.apk(AndroidAbi::X86), Some(size));
        assert_eq!(release.apk(AndroidAbi::ArmeabiV7a), None);
        assert_eq!(AndroidApkSize::new(0), Err(AndroidAppReleaseError::ApkSize));
    }
}
