//! The `PushWard` key file, which the owner keeps and Mimux reads on each request and never
//! writes.

use std::{
    fs::{File, OpenOptions},
    io::{self, Read as _},
    path::{Path, PathBuf},
};

use anyhow::Context as _;
use mimux_models::phone_card::{PhoneCardFailure, PhoneCardKeyProblem};

use super::PublishFailure;

const KEY_FILE_BYTES_MAX: u64 = 1024;
#[cfg(unix)]
const MODE_OTHERS: u32 = 0o077;

/// A key as requests send it: trimmed, and only visible ASCII, so it fits an HTTP header. It has
/// no `Debug`, which keeps it out of logs.
pub(super) struct PushWardKey(String);

impl PushWardKey {
    pub(super) async fn read(path: PathBuf) -> Result<Self, PublishFailure> {
        tokio::task::spawn_blocking(move || Self::read_blocking(&path))
            .await
            .context("reading the PushWard key file stopped")
            .map_err(|error| problem(PhoneCardKeyProblem::Unreadable, error))?
    }

    fn read_blocking(path: &Path) -> Result<Self, PublishFailure> {
        let unreadable = |error: io::Error| problem(PhoneCardKeyProblem::Unreadable, error.into());
        let file = open(path).map_err(|error| match error.kind() {
            io::ErrorKind::NotFound => problem(PhoneCardKeyProblem::Missing, error.into()),
            _ => unreadable(error),
        })?;
        let metadata = file.metadata().map_err(unreadable)?;
        if !metadata.is_file() {
            return Err(problem(
                PhoneCardKeyProblem::Unreadable,
                anyhow::anyhow!("the PushWard key path is not a file"),
            ));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;

            let mode = metadata.permissions().mode();
            if mode & MODE_OTHERS != 0 {
                return Err(problem(
                    PhoneCardKeyProblem::ReadableByOthers,
                    anyhow::anyhow!("the PushWard key file has mode {:o}", mode & 0o777),
                ));
            }
        }
        let mut bytes = Vec::new();
        file.take(KEY_FILE_BYTES_MAX + 1)
            .read_to_end(&mut bytes)
            .map_err(unreadable)?;
        if bytes.len() as u64 > KEY_FILE_BYTES_MAX {
            return Err(problem(
                PhoneCardKeyProblem::TooLarge,
                anyhow::anyhow!("the PushWard key file exceeds {KEY_FILE_BYTES_MAX} bytes"),
            ));
        }
        Self::parse(&bytes)
    }

    fn parse(bytes: &[u8]) -> Result<Self, PublishFailure> {
        let key = bytes.trim_ascii();
        if key.is_empty() {
            return Err(problem(
                PhoneCardKeyProblem::Empty,
                anyhow::anyhow!("the PushWard key file is empty"),
            ));
        }
        match std::str::from_utf8(key) {
            Ok(key) if key.bytes().all(|byte| byte.is_ascii_graphic()) => Ok(Self(key.to_owned())),
            _ => Err(problem(
                PhoneCardKeyProblem::Malformed,
                anyhow::anyhow!("the PushWard key holds characters a header cannot carry"),
            )),
        }
    }

    pub(super) fn as_str(&self) -> &str {
        &self.0
    }
}

/// Opens `path` without waiting on a pipe no one writes.
fn open(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;

        options.custom_flags(libc::O_NONBLOCK);
    }
    options.open(path)
}

const fn problem(problem: PhoneCardKeyProblem, detail: anyhow::Error) -> PublishFailure {
    PublishFailure::new(PhoneCardFailure::Key(problem), detail)
}
