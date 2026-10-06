use std::path::Path;

use mimux_ast_parser::{SyntaxLanguage, SyntaxToken};
use mimux_models::files::AbsoluteFilePath;

use crate::ports::{FileSystem, FileSystemError, FileSystemErrorKind, OpenedPath};

pub(super) const MAX_READ_BYTES: u64 = 100 * 1024 * 1024;
/// Keeps Tree-sitter work per preview within a few hundred milliseconds.
const SYNTAX_HIGHLIGHT_BYTES_MAX: usize = 512 * 1024;

#[derive(Debug)]
pub struct ReadFile {
    pub path: Option<AbsoluteFilePath>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileContents {
    pub content_type: String,
    pub bytes: Vec<u8>,
    /// Byte ranges over `bytes` when they are highlightable source text.
    pub syntax_tokens: Option<Vec<SyntaxToken>>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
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

impl From<mimux_models::files::AbsoluteFilePathError> for Error {
    fn from(error: mimux_models::files::AbsoluteFilePathError) -> Self {
        Self::PathMustBeAbsolute { path: error.path }
    }
}

impl Error {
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

    fn from_file_system(path: String, error: FileSystemError) -> Self {
        match error.kind {
            FileSystemErrorKind::NotFound => Self::NotFound {
                path,
                message: error.message,
            },
            FileSystemErrorKind::PermissionDenied => Self::PermissionDenied {
                path,
                message: error.message,
            },
            FileSystemErrorKind::Unexpected => Self::Unexpected {
                path,
                message: error.message,
            },
        }
    }
}

pub fn execute(query: ReadFile, file_system: &dyn FileSystem) -> Result<FileContents, Error> {
    let (raw, opened) = open(query, file_system)?;
    read_opened(raw, opened, MAX_READ_BYTES)
}

pub(super) fn open(
    query: ReadFile,
    file_system: &dyn FileSystem,
) -> Result<(String, Box<dyn OpenedPath>), Error> {
    let requested = query.path.ok_or(Error::MissingPath)?;
    let opened = match file_system.open(requested.as_path()) {
        Ok(opened) => opened,
        Err(error) => return Err(Error::from_file_system(requested.into_inner(), error)),
    };
    Ok((requested.into_inner(), opened))
}

pub(super) fn read_opened(
    raw: String,
    mut opened: Box<dyn OpenedPath>,
    bytes_max: u64,
) -> Result<FileContents, Error> {
    let canonical = opened.path().to_path_buf();
    let metadata_len = check_metadata(&raw, opened.as_ref(), bytes_max)?;
    let bytes = opened
        .read_bounded(bytes_max)
        .map_err(|error| Error::from_file_system(raw.clone(), error))?;
    let bytes_read = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if bytes_read > bytes_max {
        return Err(Error::TooLarge {
            path: raw,
            size: metadata_len.max(bytes_read),
        });
    }

    let syntax_tokens = SyntaxLanguage::from_path(Path::new(&raw))
        .or_else(|| SyntaxLanguage::from_path(&canonical))
        .and_then(|language| syntax_tokens_for(language, &bytes));
    Ok(FileContents {
        content_type: content_type_for(&canonical, &bytes),
        bytes,
        syntax_tokens,
    })
}

pub(super) fn check_metadata(
    raw: &str,
    opened: &dyn OpenedPath,
    bytes_max: u64,
) -> Result<u64, Error> {
    let metadata = opened.metadata();
    if !metadata.is_file {
        return Err(Error::NotFile {
            path: raw.to_owned(),
        });
    }
    let metadata_len = metadata.len;
    if metadata_len > bytes_max {
        return Err(Error::TooLarge {
            path: raw.to_owned(),
            size: metadata_len,
        });
    }
    Ok(metadata_len)
}

/// Highlighting is best-effort: oversized, non-UTF-8, or unparseable text
/// still previews without tokens.
fn syntax_tokens_for(language: SyntaxLanguage, bytes: &[u8]) -> Option<Vec<SyntaxToken>> {
    if bytes.len() > SYNTAX_HIGHLIGHT_BYTES_MAX {
        return None;
    }
    let source = std::str::from_utf8(bytes).ok()?;
    mimux_ast_parser::highlight(language, source).ok()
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
    #[cfg(unix)]
    use std::os::unix::fs::symlink;
    use std::{
        path::{Path, PathBuf},
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        },
    };

    use mimux_ast_parser::SyntaxTokenClass;

    use super::*;
    use crate::{
        files::{read_file, test_support::TempFileSystem},
        ports::{BoundedFileDirectoryEntries, FileMetadata, FileSystemProbe, OpenedPath},
    };

    struct BoundaryFileSystem {
        len: u64,
        home_dir_called: Arc<AtomicBool>,
        read_called: Arc<AtomicBool>,
    }

    impl BoundaryFileSystem {
        fn new(len: u64) -> Self {
            Self {
                len,
                home_dir_called: Arc::new(AtomicBool::new(false)),
                read_called: Arc::new(AtomicBool::new(false)),
            }
        }

        fn read_called(&self) -> bool {
            self.read_called.load(Ordering::SeqCst)
        }

        fn home_dir_called(&self) -> bool {
            self.home_dir_called.load(Ordering::SeqCst)
        }
    }

    impl FileSystemProbe for BoundaryFileSystem {
        fn home_dir(&self) -> Option<PathBuf> {
            self.home_dir_called.store(true, Ordering::SeqCst);
            None
        }

        fn metadata(&self, _path: &Path) -> Result<FileMetadata, FileSystemError> {
            Ok(FileMetadata {
                is_dir: false,
                is_file: true,
                len: self.len,
                modified: None,
            })
        }
    }

    impl FileSystem for BoundaryFileSystem {
        fn open(&self, path: &Path) -> Result<Box<dyn OpenedPath>, FileSystemError> {
            assert!(path.is_absolute(), "read_file passed a relative path");
            Ok(Box::new(BoundaryOpenedPath {
                path: path.to_path_buf(),
                metadata: FileMetadata {
                    is_dir: false,
                    is_file: true,
                    len: self.len,
                    modified: None,
                },
                bytes: b"fixture".to_vec(),
                read_called: self.read_called.clone(),
            }))
        }
    }

    struct BoundaryOpenedPath {
        path: PathBuf,
        metadata: FileMetadata,
        bytes: Vec<u8>,
        read_called: Arc<AtomicBool>,
    }

    impl OpenedPath for BoundaryOpenedPath {
        fn path(&self) -> &Path {
            &self.path
        }

        fn metadata(&self) -> &FileMetadata {
            &self.metadata
        }

        fn read_dir_bounded(
            &self,
            _entries_max: usize,
        ) -> Result<BoundedFileDirectoryEntries, FileSystemError> {
            Err(FileSystemError::new(
                FileSystemErrorKind::Unexpected,
                "read_dir is not used by read_file boundary tests",
            ))
        }

        fn read_bounded(&mut self, _bytes_max: u64) -> Result<Vec<u8>, FileSystemError> {
            self.read_called.store(true, Ordering::SeqCst);
            Ok(self.bytes.clone())
        }
    }

    #[test]
    fn file_growth_past_the_read_limit_is_rejected_after_the_bounded_read() {
        let read_called = Arc::new(AtomicBool::new(false));
        let opened = Box::new(BoundaryOpenedPath {
            path: PathBuf::from("/growing.txt"),
            metadata: FileMetadata {
                is_dir: false,
                is_file: true,
                len: 1,
                modified: None,
            },
            bytes: b"abcde".to_vec(),
            read_called: read_called.clone(),
        });

        let error = read_opened("growing.txt".into(), opened, 4).unwrap_err();

        assert_eq!(
            error,
            Error::TooLarge {
                path: "growing.txt".into(),
                size: 5,
            }
        );
        assert!(read_called.load(Ordering::SeqCst));
    }

    #[test]
    fn read_opens_the_requested_absolute_path() {
        let home = tempfile::tempdir().unwrap();
        let file = home.path().join("notes.txt");
        std::fs::write(&file, "contents").unwrap();
        let file_system = TempFileSystem::new(home.path());

        let contents = read_file::execute(
            ReadFile {
                path: Some(
                    mimux_models::files::AbsoluteFilePath::try_new(
                        file.to_string_lossy().into_owned(),
                    )
                    .unwrap(),
                ),
            },
            &file_system,
        )
        .unwrap();

        assert_eq!(contents.bytes, b"contents");
    }

    #[cfg(unix)]
    #[test]
    fn read_follows_a_symlink_to_any_absolute_target() {
        let home = tempfile::tempdir().unwrap();
        let outside = home.path().join("outside.txt");
        std::fs::write(&outside, "outside").unwrap();
        let link = home.path().join("link.txt");
        symlink(&outside, &link).unwrap();
        let file_system = TempFileSystem::new(home.path());

        let contents = read_file::execute(
            ReadFile {
                path: Some(
                    mimux_models::files::AbsoluteFilePath::try_new(
                        link.to_string_lossy().into_owned(),
                    )
                    .unwrap(),
                ),
            },
            &file_system,
        )
        .unwrap();

        assert_eq!(contents.bytes, b"outside");
    }

    #[test]
    fn rejects_missing_path() {
        let home = tempfile::tempdir().unwrap();
        let file_system = TempFileSystem::new(home.path());

        let error = read_file::execute(ReadFile { path: None }, &file_system).unwrap_err();

        assert_eq!(error, Error::MissingPath);
    }

    const FIXTURE_PATH: &str = if cfg!(windows) {
        r"C:\fixture.txt"
    } else {
        "/fixture.txt"
    };

    #[test]
    fn accepts_exactly_100_mib_and_reads_the_file() {
        let file_system = BoundaryFileSystem::new(104_857_600);

        let contents = read_file::execute(
            ReadFile {
                path: Some(
                    mimux_models::files::AbsoluteFilePath::try_new(FIXTURE_PATH.to_string())
                        .unwrap(),
                ),
            },
            &file_system,
        )
        .unwrap();

        assert_eq!(contents.bytes, b"fixture");
        assert!(!file_system.home_dir_called());
        assert!(file_system.read_called());
    }

    #[test]
    fn rejects_the_first_byte_over_100_mib_before_reading() {
        let file_system = BoundaryFileSystem::new(104_857_601);

        let error = read_file::execute(
            ReadFile {
                path: Some(
                    mimux_models::files::AbsoluteFilePath::try_new(FIXTURE_PATH.to_string())
                        .unwrap(),
                ),
            },
            &file_system,
        )
        .unwrap_err();

        assert_eq!(
            error,
            Error::TooLarge {
                path: FIXTURE_PATH.to_string(),
                size: 104_857_601,
            }
        );
        assert!(
            error.to_string().contains("viewer cap is 104857600"),
            "got {error}"
        );
        assert!(!file_system.home_dir_called());
        assert!(!file_system.read_called());
    }

    #[test]
    fn extensionless_utf8_falls_back_to_text_plain() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("Makefile");
        std::fs::write(&path, "all:\n\techo hi\n").unwrap();
        let file_system = TempFileSystem::new(home.path());

        let contents = read_file::execute(
            ReadFile {
                path: Some(
                    mimux_models::files::AbsoluteFilePath::try_new(
                        path.to_string_lossy().into_owned(),
                    )
                    .unwrap(),
                ),
            },
            &file_system,
        )
        .unwrap();

        assert_eq!(contents.content_type, "text/plain; charset=utf-8");
        assert_eq!(contents.bytes, b"all:\n\techo hi\n");
    }

    #[test]
    fn extensionless_non_utf8_falls_back_to_octet_stream() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("blob");
        std::fs::write(&path, [0xff, 0x00]).unwrap();
        let file_system = TempFileSystem::new(home.path());

        let contents = read_file::execute(
            ReadFile {
                path: Some(
                    mimux_models::files::AbsoluteFilePath::try_new(
                        path.to_string_lossy().into_owned(),
                    )
                    .unwrap(),
                ),
            },
            &file_system,
        )
        .unwrap();

        assert_eq!(contents.content_type, "application/octet-stream");
        assert_eq!(contents.bytes, vec![0xff, 0x00]);
    }

    #[test]
    fn extension_guess_beats_utf8_sniffing() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("notes.md");
        std::fs::write(&path, "# hi\n").unwrap();
        let file_system = TempFileSystem::new(home.path());

        let contents = read_file::execute(
            ReadFile {
                path: Some(
                    mimux_models::files::AbsoluteFilePath::try_new(
                        path.to_string_lossy().into_owned(),
                    )
                    .unwrap(),
                ),
            },
            &file_system,
        )
        .unwrap();

        assert!(contents.content_type.starts_with("text/markdown"));
    }

    fn read_path(file_system: &TempFileSystem, path: &Path) -> FileContents {
        read_file::execute(
            ReadFile {
                path: Some(
                    mimux_models::files::AbsoluteFilePath::try_new(
                        path.to_string_lossy().into_owned(),
                    )
                    .unwrap(),
                ),
            },
            file_system,
        )
        .unwrap()
    }

    #[test]
    fn supported_source_carries_syntax_tokens() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("main.rs");
        std::fs::write(&path, "fn main() {}\n").unwrap();
        let file_system = TempFileSystem::new(home.path());

        let tokens = read_path(&file_system, &path).syntax_tokens.unwrap();

        assert_eq!(tokens[0].byte_range(), 0..2);
        assert_eq!(tokens[0].class(), SyntaxTokenClass::Keyword);
    }

    #[cfg(unix)]
    #[test]
    fn requested_name_selects_the_language_of_an_extensionless_symlink_target() {
        let home = tempfile::tempdir().unwrap();
        let target = home.path().join("zshrc");
        std::fs::write(&target, "export PATH=\"$HOME/bin\"\n").unwrap();
        let link = home.path().join(".zshrc");
        symlink(&target, &link).unwrap();
        let file_system = TempFileSystem::new(home.path());

        assert!(read_path(&file_system, &link).syntax_tokens.is_some());
        assert_eq!(read_path(&file_system, &target).syntax_tokens, None);
    }

    #[test]
    fn oversized_or_non_utf8_source_previews_without_syntax_tokens() {
        let home = tempfile::tempdir().unwrap();
        let oversized = home.path().join("large.rs");
        let mut source = "// comment\n".repeat(SYNTAX_HIGHLIGHT_BYTES_MAX / 11);
        source.push_str("fn main() {}\n");
        assert!(source.len() > SYNTAX_HIGHLIGHT_BYTES_MAX);
        std::fs::write(&oversized, source).unwrap();
        let non_utf8 = home.path().join("binary.rs");
        std::fs::write(&non_utf8, [b'f', b'n', 0xff]).unwrap();
        let file_system = TempFileSystem::new(home.path());

        assert_eq!(read_path(&file_system, &oversized).syntax_tokens, None);
        assert_eq!(read_path(&file_system, &non_utf8).syntax_tokens, None);
    }

    #[test]
    fn rejects_empty_paths_during_construction() {
        assert_eq!(
            AbsoluteFilePath::try_new(String::new()).map_err(Error::from),
            Err(Error::PathMustBeAbsolute {
                path: String::new()
            })
        );
    }
}
