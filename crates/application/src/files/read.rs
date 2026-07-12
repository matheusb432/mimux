//! `GET /fs/read`: read one canonical file path as raw bytes plus the
//! best-guess content type for the phone viewer.

use std::path::Path;

use thiserror::Error;

use super::absolute_path;
use crate::ports::{FileSystem, FileSystemError, FileSystemErrorKind};

pub const MAX_READ_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Debug)]
pub struct ReadFile {
    pub path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileContents {
    pub content_type: String,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ReadFileError {
    #[error("missing path")]
    MissingPath,
    #[error("path must be absolute")]
    PathMustBeAbsolute { path: String },
    #[error("{message}")]
    NotFound { path: String, message: String },
    #[error("{message}")]
    PermissionDenied { path: String, message: String },
    #[error("{message}")]
    Unexpected { path: String, message: String },
    #[error("not a file")]
    NotFile { path: String },
    #[error("file too large ({size} bytes; viewer cap is {MAX_READ_BYTES})")]
    TooLarge { path: String, size: u64 },
}

impl ReadFileError {
    #[must_use]
    pub fn path(&self) -> &str {
        match self {
            Self::MissingPath => "",
            Self::PathMustBeAbsolute { path }
            | Self::NotFound { path, .. }
            | Self::PermissionDenied { path, .. }
            | Self::Unexpected { path, .. }
            | Self::NotFile { path }
            | Self::TooLarge { path, .. } => path,
        }
    }

    fn from_fs(path: String, err: FileSystemError) -> Self {
        match err.kind {
            FileSystemErrorKind::NotFound => Self::NotFound {
                path,
                message: err.message,
            },
            FileSystemErrorKind::PermissionDenied => Self::PermissionDenied {
                path,
                message: err.message,
            },
            FileSystemErrorKind::Unexpected => Self::Unexpected {
                path,
                message: err.message,
            },
        }
    }
}

/// Handles [`ReadFile`] over the filesystem port.
#[cqrsy::handler(query)]
pub fn handle(fs: &impl FileSystem, query: ReadFile) -> Result<FileContents, ReadFileError> {
    let raw = query.path.ok_or(ReadFileError::MissingPath)?;
    let requested = absolute_path(&raw)
        .ok_or_else(|| ReadFileError::PathMustBeAbsolute { path: raw.clone() })?;
    let canonical = fs
        .canonicalize(&requested)
        .map_err(|err| ReadFileError::from_fs(raw.clone(), err))?;
    let metadata = fs
        .metadata(&canonical)
        .map_err(|err| ReadFileError::from_fs(raw.clone(), err))?;
    if !metadata.is_file {
        return Err(ReadFileError::NotFile { path: raw });
    }
    if metadata.len > MAX_READ_BYTES {
        return Err(ReadFileError::TooLarge {
            path: raw,
            size: metadata.len,
        });
    }
    let bytes = fs
        .read(&canonical)
        .map_err(|err| ReadFileError::from_fs(raw.clone(), err))?;
    Ok(FileContents {
        content_type: content_type_for(&canonical, &bytes),
        bytes,
    })
}

fn content_type_for(path: &Path, bytes: &[u8]) -> String {
    match mime_guess::from_path(path).first() {
        Some(mime) => mime.to_string(),
        None if std::str::from_utf8(bytes).is_ok() => "text/plain; charset=utf-8".into(),
        None => "application/octet-stream".into(),
    }
}

#[cfg(test)]
mod tests {
    use cqrsy::Sender;

    use super::*;
    use crate::{ports::FileMetadata, testing::FakeFileSystem};

    fn handler(fs: FakeFileSystem) -> ReadFileHandler<FakeFileSystem> {
        ReadFileHandler { fs }
    }

    #[test]
    fn rejects_missing_path() {
        let err = handler(FakeFileSystem::default())
            .send_now(ReadFile { path: None })
            .unwrap_err();

        assert_eq!(err, ReadFileError::MissingPath);
    }

    #[test]
    fn caps_oversized_files_at_the_viewer_limit() {
        let path = "/tmp/big.txt";
        let canonical = "/real/tmp/big.txt";
        let err = handler(
            FakeFileSystem::default()
                .with_canonical(path, canonical)
                .with_metadata(
                    canonical,
                    FileMetadata {
                        is_dir: false,
                        is_file: true,
                        len: MAX_READ_BYTES + 1,
                        modified: None,
                    },
                ),
        )
        .send_now(ReadFile {
            path: Some(path.into()),
        })
        .unwrap_err();

        assert_eq!(
            err,
            ReadFileError::TooLarge {
                path: path.into(),
                size: MAX_READ_BYTES + 1,
            }
        );
    }

    #[test]
    fn extensionless_utf8_falls_back_to_text_plain() {
        let path = "/tmp/Makefile";
        let canonical = "/real/tmp/Makefile";
        let got = handler(
            FakeFileSystem::default()
                .with_canonical(path, canonical)
                .with_metadata(
                    canonical,
                    FileMetadata {
                        is_dir: false,
                        is_file: true,
                        len: 13,
                        modified: None,
                    },
                )
                .with_file(canonical, b"all:\n\techo hi\n"),
        )
        .send_now(ReadFile {
            path: Some(path.into()),
        })
        .unwrap();

        assert_eq!(got.content_type, "text/plain; charset=utf-8");
        assert_eq!(got.bytes, b"all:\n\techo hi\n");
    }

    #[test]
    fn extensionless_non_utf8_falls_back_to_octet_stream() {
        let path = "/tmp/blob";
        let canonical = "/real/tmp/blob";
        let got = handler(
            FakeFileSystem::default()
                .with_canonical(path, canonical)
                .with_metadata(
                    canonical,
                    FileMetadata {
                        is_dir: false,
                        is_file: true,
                        len: 2,
                        modified: None,
                    },
                )
                .with_file(canonical, &[0xff, 0x00]),
        )
        .send_now(ReadFile {
            path: Some(path.into()),
        })
        .unwrap();

        assert_eq!(got.content_type, "application/octet-stream");
        assert_eq!(got.bytes, vec![0xff, 0x00]);
    }

    #[test]
    fn extension_guess_beats_utf8_sniffing() {
        let path = "/tmp/notes.md";
        let canonical = "/real/tmp/notes.md";
        let got = handler(
            FakeFileSystem::default()
                .with_canonical(path, canonical)
                .with_metadata(
                    canonical,
                    FileMetadata {
                        is_dir: false,
                        is_file: true,
                        len: 5,
                        modified: None,
                    },
                )
                .with_file(canonical, b"# hi\n"),
        )
        .send_now(ReadFile {
            path: Some(path.into()),
        })
        .unwrap();

        assert!(got.content_type.starts_with("text/markdown"));
    }

    #[test]
    fn rejects_empty_paths() {
        let err = handler(FakeFileSystem::default())
            .send_now(ReadFile {
                path: Some(String::new()),
            })
            .unwrap_err();

        assert_eq!(
            err,
            ReadFileError::PathMustBeAbsolute {
                path: String::new()
            }
        );
    }
}
