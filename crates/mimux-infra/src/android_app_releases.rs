//! The directory where the server keeps the newest build of Mimux's Android app it holds: one
//! `release.json` naming the build and an APK file for each of its ABIs.

use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, Read as _, Write as _},
    mem::DropGuard,
    path::{Path, PathBuf},
};

use mimux_application::android_app::{
    AndroidAppReleaseStore, AndroidAppReleaseStoreError,
    publish_android_app_release::PublishAndroidAppRelease,
};
use mimux_models::android_app::{
    AndroidAbi, AndroidApkSize, AndroidAppRelease, AndroidVersionCode,
};
use mimux_wire::android_app::{android_app_release_from_json, android_app_release_to_json};
use tempfile::NamedTempFile;

const RELEASE_FILE_NAME: &str = "release.json";
const APK_EXTENSION: &str = "apk";

#[derive(Clone, Debug)]
pub struct AndroidAppReleaseDirectory {
    path: PathBuf,
}

impl AndroidAppReleaseDirectory {
    #[must_use]
    pub const fn new(path: PathBuf) -> Self {
        Self { path }
    }

    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    fn read_release(&self) -> Result<Option<AndroidAppRelease>, AndroidAppReleaseStoreError> {
        let path = self.path.join(RELEASE_FILE_NAME);
        let json = match fs::read(&path) {
            Ok(json) => json,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(io_error("read", &path)(error)),
        };
        android_app_release_from_json(&json)
            .map(Some)
            .map_err(|error| AndroidAppReleaseStoreError::Corrupt {
                path,
                reason: error.to_string(),
            })
    }

    fn publish(
        &self,
        observed: Option<AndroidAppRelease>,
        request: PublishAndroidAppRelease,
    ) -> Result<AndroidAppRelease, AndroidAppReleaseStoreError> {
        fs::create_dir_all(&self.path).map_err(io_error("create", &self.path))?;
        // Publishers run in separate processes. Keep the lock through cleanup so an earlier
        // publisher cannot delete the APKs a later one is about to advertise.
        let lock_path = self.path.join(".publish.lock");
        let lock = File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&lock_path)
            .map_err(io_error("open", &lock_path))?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(fs::TryLockError::WouldBlock) => {
                return Err(AndroidAppReleaseStoreError::ConcurrentPublish);
            }
            Err(fs::TryLockError::Error(error)) => return Err(io_error("lock", &lock_path)(error)),
        }
        if self.read_release()? != observed {
            return Err(AndroidAppReleaseStoreError::ConcurrentPublish);
        }
        let previous = match observed {
            Some(held) if held.version_code() == request.version_code => {
                self.verify_retry(&held, &request)?;
                return Ok(held);
            }
            previous => previous,
        };

        let mut pending = DropGuard::new(Vec::<PathBuf>::new(), remove_apks);
        let mut sizes = BTreeMap::new();
        for (abi, source) in &request.apks {
            let path = self.apk_file(request.version_code, *abi);
            let mut temporary = self.temporary_file()?;
            let size = copy_apk(source, &mut temporary)?;
            persist(temporary, &path)?;
            pending.push(path);
            sizes.insert(*abi, size);
        }
        let release_file = self.path.join(RELEASE_FILE_NAME);
        let release = AndroidAppRelease::new(request.version_name, request.version_code, sizes)
            .map_err(|error| AndroidAppReleaseStoreError::Corrupt {
                path: release_file.clone(),
                reason: error.to_string(),
            })?;
        let json = android_app_release_to_json(&release).map_err(|error| {
            AndroidAppReleaseStoreError::Corrupt {
                path: release_file.clone(),
                reason: error.to_string(),
            }
        })?;
        let mut manifest = self.temporary_file()?;
        manifest
            .write_all(json.as_bytes())
            .map_err(io_error("write", &release_file))?;
        persist(manifest, &release_file)?;
        drop(DropGuard::dismiss(pending));
        if let Some(previous) = previous {
            remove_apks(
                previous
                    .apks()
                    .map(|(abi, _)| self.apk_file(previous.version_code(), abi)),
            );
        }
        Ok(release)
    }

    fn temporary_file(&self) -> Result<NamedTempFile, AndroidAppReleaseStoreError> {
        NamedTempFile::new_in(&self.path).map_err(io_error("stage a file in", &self.path))
    }

    fn verify_retry(
        &self,
        held: &AndroidAppRelease,
        request: &PublishAndroidAppRelease,
    ) -> Result<(), AndroidAppReleaseStoreError> {
        let conflict = AndroidAppReleaseStoreError::VersionConflict(request.version_code);
        if held.version_name() != &request.version_name || held.apks().count() != request.apks.len()
        {
            return Err(conflict);
        }
        for (abi, size) in held.apks() {
            let Some(source) = request.apks.get(&abi) else {
                return Err(conflict);
            };
            let published = self.apk_file(request.version_code, abi);
            if !same_contents(source, &published, size)
                .map_err(io_error("compare with the published APK", source))?
            {
                return Err(conflict);
            }
        }
        Ok(())
    }
}

fn remove_apks(paths: impl IntoIterator<Item = PathBuf>) {
    for path in paths {
        if let Err(error) = fs::remove_file(&path) {
            tracing::warn!(%error, path = %path.display(), "could not remove unused Android APK");
        }
    }
}

fn copy_apk(
    source: &Path,
    temporary: &mut NamedTempFile,
) -> Result<AndroidApkSize, AndroidAppReleaseStoreError> {
    let metadata = fs::metadata(source).map_err(io_error("inspect", source))?;
    if !metadata.is_file() {
        return Err(AndroidAppReleaseStoreError::Corrupt {
            path: source.to_owned(),
            reason: "expected a regular APK file".to_owned(),
        });
    }
    let size = AndroidApkSize::new(metadata.len()).map_err(|error| {
        AndroidAppReleaseStoreError::Corrupt {
            path: source.to_owned(),
            reason: error.to_string(),
        }
    })?;
    let input = File::open(source).map_err(io_error("open", source))?;
    let length = io::copy(&mut input.take(size.bytes().saturating_add(1)), temporary)
        .map_err(io_error("copy", source))?;
    if length != size.bytes() {
        return Err(AndroidAppReleaseStoreError::Corrupt {
            path: source.to_owned(),
            reason: "APK length changed during publication".to_owned(),
        });
    }
    Ok(size)
}

fn same_contents(source: &Path, published: &Path, size: AndroidApkSize) -> io::Result<bool> {
    let metadata = fs::metadata(source)?;
    if !metadata.is_file() || metadata.len() != size.bytes() {
        return Ok(false);
    }
    let mut source = File::open(source)?;
    let mut published = File::open(published)?;
    let mut remaining = size.bytes();
    if published.metadata()?.len() != remaining {
        return Ok(false);
    }
    let mut offered = [0; 8192];
    let mut held = [0; 8192];
    while remaining > 0 {
        let length = usize::try_from(remaining)
            .unwrap_or(usize::MAX)
            .min(held.len());
        source.read_exact(&mut offered[..length])?;
        published.read_exact(&mut held[..length])?;
        if offered[..length] != held[..length] {
            return Ok(false);
        }
        remaining -= length as u64;
    }
    Ok(true)
}

fn persist(temporary: NamedTempFile, path: &Path) -> Result<(), AndroidAppReleaseStoreError> {
    temporary
        .persist(path)
        .map_err(|error| io_error("rename into", path)(error.error))?;
    Ok(())
}

fn io_error(
    action: &'static str,
    path: &Path,
) -> impl FnOnce(io::Error) -> AndroidAppReleaseStoreError {
    let path = path.to_path_buf();
    move |source| AndroidAppReleaseStoreError::Io {
        action,
        path,
        source,
    }
}

impl AndroidAppReleaseStore for AndroidAppReleaseDirectory {
    async fn current(&self) -> Result<Option<AndroidAppRelease>, AndroidAppReleaseStoreError> {
        let directory = self.clone();
        tokio::task::spawn_blocking(move || directory.read_release())
            .await
            .map_err(|error| io_error("read from", &self.path)(io::Error::other(error)))?
    }

    async fn replace(
        &self,
        observed: Option<AndroidAppRelease>,
        request: PublishAndroidAppRelease,
    ) -> Result<AndroidAppRelease, AndroidAppReleaseStoreError> {
        let directory = self.clone();
        tokio::task::spawn_blocking(move || directory.publish(observed, request))
            .await
            .map_err(|error| io_error("publish in", &self.path)(io::Error::other(error)))?
    }

    fn apk_file(&self, version_code: AndroidVersionCode, abi: AndroidAbi) -> PathBuf {
        self.path
            .join(format!("{version_code}-{abi}.{APK_EXTENSION}"))
    }
}
