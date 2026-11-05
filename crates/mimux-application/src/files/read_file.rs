use std::{num::NonZeroU32, path::Path, time::UNIX_EPOCH};

use mimux_ast_parser::{SyntaxLanguage, SyntaxToken};
use mimux_models::{
    file_preview::{FilePreviewKind, is_text_content_type},
    files::{AbsoluteFilePath, FileVersion},
};

use crate::ports::{FileMetadata, FileSystem, FileSystemError, FileSystemErrorKind, OpenedPath};

mod preview_image;

pub(super) const MAX_READ_BYTES: u64 = 100 * 1024 * 1024;
/// Keeps Tree-sitter work per preview within a few hundred milliseconds.
const SYNTAX_HIGHLIGHT_BYTES_MAX: usize = 512 * 1024;
/// How much of a file [`viewed_content_type`] inspects, as Git does: binary formats hold a NUL
/// this early, and text that strays one later still reads.
const TEXT_SNIFF_BYTES_MAX: usize = 8000;

#[derive(Debug)]
pub struct ReadFile {
    pub path: Option<AbsoluteFilePath>,
    /// Reads only what a preview shows; `None` reads the whole file.
    pub preview: Option<FilePreviewBounds>,
    /// A version an earlier read returned; a file that still has it reads as unchanged.
    pub version_known: Option<FileVersion>,
}

impl ReadFile {
    #[must_use]
    pub const fn whole(path: AbsoluteFilePath) -> Self {
        Self {
            path: Some(path),
            preview: None,
            version_known: None,
        }
    }
}

/// How much of a file a preview reads.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FilePreviewBounds {
    /// Text past this many bytes is left out; capped at the whole-read limit.
    pub text_bytes_max: u64,
    /// Larger raster images are scaled down to this longer edge; `None` keeps them whole.
    pub image_edge_pixels_max: Option<NonZeroU32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileContents {
    pub content_type: String,
    pub bytes: Vec<u8>,
    /// Byte ranges over `bytes` when they are highlightable source text.
    pub syntax_tokens: Option<Vec<SyntaxToken>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileRead {
    pub size_bytes: u64,
    /// `None` when the file system reports no modification time.
    pub version: Option<FileVersion>,
    pub content: FileReadContent,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileReadContent {
    Whole(FileContents),
    /// The start of a text file longer than the preview's text bound, ending at a UTF-8
    /// character boundary.
    Start(FileContents),
    /// An image re-encoded within the preview's edge bound.
    DownscaledImage(FileContents),
    /// A preview shows nothing of this content, such as an archive or audio.
    MetadataOnly {
        content_type: String,
    },
    /// The file still has the version the request named.
    Unchanged,
}

impl FileRead {
    /// The whole file's contents, which a read without preview bounds or a known version returns.
    #[must_use]
    pub fn into_whole(self) -> Option<FileContents> {
        match self.content {
            FileReadContent::Whole(contents) => Some(contents),
            _ => None,
        }
    }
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

pub fn execute(query: ReadFile, file_system: &dyn FileSystem) -> Result<FileRead, Error> {
    let preview = query.preview;
    let version_known = query.version_known.clone();
    let (raw, opened) = open(query, file_system)?;
    let metadata = check_file(&raw, opened.as_ref())?;
    let version = version_for(&metadata);
    let content = if version.is_some() && version == version_known {
        FileReadContent::Unchanged
    } else {
        match preview {
            None => FileReadContent::Whole(read_whole(raw, opened)?),
            Some(bounds) => read_preview(raw, opened, bounds)?,
        }
    };
    Ok(FileRead {
        size_bytes: metadata.len,
        version,
        content,
    })
}

fn version_for(metadata: &FileMetadata) -> Option<FileVersion> {
    let modified = metadata.modified?.duration_since(UNIX_EPOCH).ok()?;
    Some(FileVersion::from_modified(modified, metadata.len))
}

fn read_whole(raw: String, opened: Box<dyn OpenedPath>) -> Result<FileContents, Error> {
    let kind = FilePreviewKind::from_path(&raw);
    let mut contents = read_opened(raw, opened, MAX_READ_BYTES)?;
    if !matches!(kind, FilePreviewKind::Image | FilePreviewKind::Audio) {
        contents.content_type = viewed_content_type(contents.content_type, &contents.bytes);
    }
    Ok(contents)
}

fn read_preview(
    raw: String,
    mut opened: Box<dyn OpenedPath>,
    bounds: FilePreviewBounds,
) -> Result<FileReadContent, Error> {
    let canonical = opened.path().to_path_buf();
    match FilePreviewKind::from_path(&raw) {
        FilePreviewKind::Audio => Ok(FileReadContent::MetadataOnly {
            content_type: content_type_for(&canonical, &[]),
        }),
        FilePreviewKind::Image => {
            let contents = read_opened(raw, opened, MAX_READ_BYTES)?;
            let downscaled = bounds.image_edge_pixels_max.and_then(|edge_pixels_max| {
                preview_image::downscale(&canonical, &contents.bytes, edge_pixels_max)
            });
            Ok(match downscaled {
                Some(image) => FileReadContent::DownscaledImage(FileContents {
                    content_type: image.content_type.to_owned(),
                    bytes: image.bytes,
                    syntax_tokens: None,
                }),
                None => FileReadContent::Whole(contents),
            })
        }
        FilePreviewKind::Document(_) | FilePreviewKind::Text => {
            let text_bytes_max = bounds.text_bytes_max.min(MAX_READ_BYTES);
            let mut bytes = opened
                .read_bounded(text_bytes_max)
                .map_err(|error| Error::from_file_system(raw.clone(), error))?;
            let bytes_read = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
            let truncated = bytes_read > text_bytes_max || opened.metadata().len > text_bytes_max;
            if truncated {
                bytes.truncate(usize::try_from(text_bytes_max).unwrap_or(usize::MAX));
                bytes.truncate(complete_utf8_len(&bytes));
            }
            let content_type = viewed_content_type(content_type_for(&canonical, &bytes), &bytes);
            if !is_text_content_type(&content_type) {
                return Ok(FileReadContent::MetadataOnly { content_type });
            }
            let contents = FileContents {
                syntax_tokens: syntax_tokens_for_path(&raw, &canonical, &bytes),
                content_type,
                bytes,
            };
            Ok(if truncated {
                FileReadContent::Start(contents)
            } else {
                FileReadContent::Whole(contents)
            })
        }
    }
}

/// The length of `bytes` without a UTF-8 sequence that its end cuts short. Invalid text keeps
/// its length, so a lossy preview still shows every byte.
fn complete_utf8_len(bytes: &[u8]) -> usize {
    match std::str::from_utf8(bytes) {
        Err(error) if error.error_len().is_none() => error.valid_up_to(),
        Ok(_) | Err(_) => bytes.len(),
    }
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

    Ok(FileContents {
        content_type: content_type_for(&canonical, &bytes),
        syntax_tokens: syntax_tokens_for_path(&raw, &canonical, &bytes),
        bytes,
    })
}

fn check_file(raw: &str, opened: &dyn OpenedPath) -> Result<FileMetadata, Error> {
    let metadata = opened.metadata();
    if !metadata.is_file {
        return Err(Error::NotFile {
            path: raw.to_owned(),
        });
    }
    Ok(metadata.clone())
}

pub(super) fn check_metadata(
    raw: &str,
    opened: &dyn OpenedPath,
    bytes_max: u64,
) -> Result<u64, Error> {
    let metadata_len = check_file(raw, opened)?.len;
    if metadata_len > bytes_max {
        return Err(Error::TooLarge {
            path: raw.to_owned(),
            size: metadata_len,
        });
    }
    Ok(metadata_len)
}

fn syntax_tokens_for_path(raw: &str, canonical: &Path, bytes: &[u8]) -> Option<Vec<SyntaxToken>> {
    SyntaxLanguage::from_path(Path::new(raw))
        .or_else(|| SyntaxLanguage::from_path(canonical))
        .and_then(|language| syntax_tokens_for(language, bytes))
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

/// `named`, unless the bytes show the name misjudged text: guesses call `.sql` an application and
/// `.ts` a video. The text may be in a legacy encoding, which previews show lossily.
fn viewed_content_type(named: String, bytes: &[u8]) -> String {
    let binary = bytes
        .iter()
        .take(TEXT_SNIFF_BYTES_MAX)
        .any(|byte| *byte == 0);
    if binary || is_text_content_type(&named) {
        named
    } else {
        "text/plain".to_owned()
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
        bytes: Vec<u8>,
        home_dir_called: Arc<AtomicBool>,
        read_called: Arc<AtomicBool>,
    }

    impl BoundaryFileSystem {
        fn new(len: u64) -> Self {
            Self {
                len,
                bytes: b"fixture".to_vec(),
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
                bytes: self.bytes.clone(),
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
                preview: None,
                version_known: None,
                path: Some(
                    mimux_models::files::AbsoluteFilePath::try_new(
                        file.to_string_lossy().into_owned(),
                    )
                    .unwrap(),
                ),
            },
            &file_system,
        )
        .unwrap()
        .into_whole()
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
                preview: None,
                version_known: None,
                path: Some(
                    mimux_models::files::AbsoluteFilePath::try_new(
                        link.to_string_lossy().into_owned(),
                    )
                    .unwrap(),
                ),
            },
            &file_system,
        )
        .unwrap()
        .into_whole()
        .unwrap();

        assert_eq!(contents.bytes, b"outside");
    }

    #[test]
    fn rejects_missing_path() {
        let home = tempfile::tempdir().unwrap();
        let file_system = TempFileSystem::new(home.path());

        let error = read_file::execute(
            ReadFile {
                path: None,
                preview: None,
                version_known: None,
            },
            &file_system,
        )
        .unwrap_err();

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
                preview: None,
                version_known: None,
                path: Some(
                    mimux_models::files::AbsoluteFilePath::try_new(FIXTURE_PATH.to_string())
                        .unwrap(),
                ),
            },
            &file_system,
        )
        .unwrap()
        .into_whole()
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
                preview: None,
                version_known: None,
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
                preview: None,
                version_known: None,
                path: Some(
                    mimux_models::files::AbsoluteFilePath::try_new(
                        path.to_string_lossy().into_owned(),
                    )
                    .unwrap(),
                ),
            },
            &file_system,
        )
        .unwrap()
        .into_whole()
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
                preview: None,
                version_known: None,
                path: Some(
                    mimux_models::files::AbsoluteFilePath::try_new(
                        path.to_string_lossy().into_owned(),
                    )
                    .unwrap(),
                ),
            },
            &file_system,
        )
        .unwrap()
        .into_whole()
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
                preview: None,
                version_known: None,
                path: Some(
                    mimux_models::files::AbsoluteFilePath::try_new(
                        path.to_string_lossy().into_owned(),
                    )
                    .unwrap(),
                ),
            },
            &file_system,
        )
        .unwrap()
        .into_whole()
        .unwrap();

        assert!(contents.content_type.starts_with("text/markdown"));
    }

    fn read_path(file_system: &TempFileSystem, path: &Path) -> FileContents {
        read_file::execute(
            ReadFile {
                preview: None,
                version_known: None,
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
        .into_whole()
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

    const PREVIEW: FilePreviewBounds = FilePreviewBounds {
        text_bytes_max: 8,
        image_edge_pixels_max: NonZeroU32::new(64),
    };

    fn read_preview_of(
        file_system: &TempFileSystem,
        path: &Path,
        version_known: Option<FileVersion>,
    ) -> FileRead {
        read_file::execute(
            ReadFile {
                path: Some(AbsoluteFilePath::try_new(path.to_string_lossy().into_owned()).unwrap()),
                preview: Some(PREVIEW),
                version_known,
            },
            file_system,
        )
        .unwrap()
    }

    #[test]
    fn previews_send_the_start_of_long_text_at_a_character_boundary() {
        let home = tempfile::tempdir().unwrap();
        let long = home.path().join("server.log");
        std::fs::write(&long, "abcdefgé tail").unwrap();
        let short = home.path().join("short.txt");
        std::fs::write(&short, "abc").unwrap();
        let file_system = TempFileSystem::new(home.path());

        let long_read = read_preview_of(&file_system, &long, None);
        let short_read = read_preview_of(&file_system, &short, None);

        assert_eq!(long_read.size_bytes, 14);
        assert!(
            matches!(&long_read.content, FileReadContent::Start(start) if start.bytes == b"abcdefg"),
            "{:?}",
            long_read.content
        );
        assert!(
            matches!(&short_read.content, FileReadContent::Whole(whole) if whole.bytes == b"abc"),
            "{:?}",
            short_read.content
        );
    }

    #[test]
    fn previews_read_no_bytes_of_archives_audio_or_binary_files() {
        let home = tempfile::tempdir().unwrap();
        let file_system = TempFileSystem::new(home.path());
        for (name, bytes, content_type) in [
            (
                "archive.zip",
                b"PK\x03\x04\x14\x00 zip".as_slice(),
                "application/zip",
            ),
            ("song.mp3", b"ID3 audio".as_slice(), "audio/mpeg"),
            (
                "dump.sql",
                b"\x00\x01 sqlite".as_slice(),
                "application/x-sql",
            ),
            (
                "blob",
                b"\xff\x00\xfe binary".as_slice(),
                "application/octet-stream",
            ),
        ] {
            let path = home.path().join(name);
            std::fs::write(&path, bytes).unwrap();

            let read = read_preview_of(&file_system, &path, None);

            assert_eq!(
                read.content,
                FileReadContent::MetadataOnly {
                    content_type: content_type.to_owned()
                },
                "{name}"
            );
            assert_eq!(read.size_bytes, u64::try_from(bytes.len()).unwrap());
            assert_eq!(
                read_path(&file_system, &path).content_type,
                content_type,
                "{name}"
            );
        }
    }

    #[test]
    fn text_reads_as_text_whatever_its_name_guesses() {
        let home = tempfile::tempdir().unwrap();
        let file_system = TempFileSystem::new(home.path());
        for (name, bytes) in [
            ("schema.sql", b"abc\n".as_slice()),
            ("app.ts", b"abc\n".as_slice()),
            ("Main.java", b"abc\n".as_slice()),
            ("run.pl", b"abc\n".as_slice()),
            ("legacy.sql", b"caf\xe9\n".as_slice()),
            ("legacy", b"caf\xe9\n".as_slice()),
        ] {
            let path = home.path().join(name);
            std::fs::write(&path, bytes).unwrap();

            let preview = read_preview_of(&file_system, &path, None);

            assert!(
                matches!(&preview.content, FileReadContent::Whole(contents)
                if contents.bytes == bytes && is_text_content_type(&contents.content_type)),
                "{name}: {:?}",
                preview.content
            );
            assert!(
                is_text_content_type(&read_path(&file_system, &path).content_type),
                "{name}"
            );
        }
    }

    #[test]
    fn a_nul_past_the_sniffed_start_still_reads_as_text() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("dump.sql");
        let mut text = vec![b'a'; TEXT_SNIFF_BYTES_MAX];
        text.push(0);
        std::fs::write(&path, &text).unwrap();
        let file_system = TempFileSystem::new(home.path());

        assert!(is_text_content_type(
            &read_path(&file_system, &path).content_type
        ));
    }

    #[test]
    fn extensionless_text_previews_as_text() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("Makefile");
        std::fs::write(&path, "all:\n").unwrap();
        let file_system = TempFileSystem::new(home.path());

        let read = read_preview_of(&file_system, &path, None);

        assert!(
            matches!(read.content, FileReadContent::Whole(contents) if contents.bytes == b"all:\n")
        );
    }

    #[test]
    fn previews_of_files_past_the_whole_read_cap_still_answer() {
        let file_system = BoundaryFileSystem {
            bytes: b"PK\x03\x04\x14\x00 zip".to_vec(),
            ..BoundaryFileSystem::new(MAX_READ_BYTES + 1)
        };
        let zip = if cfg!(windows) {
            r"C:\large.zip"
        } else {
            "/large.zip"
        };

        let read = read_file::execute(
            ReadFile {
                path: Some(AbsoluteFilePath::try_new(zip.to_owned()).unwrap()),
                preview: Some(PREVIEW),
                version_known: None,
            },
            &file_system,
        )
        .unwrap();

        assert!(matches!(read.content, FileReadContent::MetadataOnly { .. }));
    }

    #[test]
    fn a_known_version_answers_unchanged_until_the_file_changes() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("notes.txt");
        std::fs::write(&path, "first").unwrap();
        let file_system = TempFileSystem::new(home.path());

        let first = read_preview_of(&file_system, &path, None);
        let version = first.version.clone().unwrap();
        let again = read_preview_of(&file_system, &path, Some(version.clone()));
        std::fs::write(&path, "second").unwrap();
        let changed = read_preview_of(&file_system, &path, Some(version.clone()));

        assert_eq!(again.content, FileReadContent::Unchanged);
        assert_eq!(again.version, Some(version.clone()));
        assert_ne!(changed.version, Some(version));
        assert!(matches!(
            changed.content,
            FileReadContent::Start(_) | FileReadContent::Whole(_)
        ));
    }

    #[test]
    fn large_images_preview_downscaled_and_read_whole_without_bounds() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("photo.png");
        let image =
            image::DynamicImage::ImageRgb8(image::ImageBuffer::from_fn(1200, 900, |x, y| {
                let noise =
                    u8::try_from((x.wrapping_mul(2_654_435_761) ^ y.wrapping_mul(40_503)) % 251)
                        .unwrap();
                image::Rgb([noise, noise.wrapping_mul(3), noise.wrapping_mul(7)])
            }));
        image.save(&path).unwrap();
        let file_system = TempFileSystem::new(home.path());

        let preview = read_preview_of(&file_system, &path, None);
        let whole = read_path(&file_system, &path);

        let downscaled = match preview.content {
            FileReadContent::DownscaledImage(downscaled) => Some(downscaled),
            _ => None,
        }
        .unwrap();
        assert_eq!(downscaled.content_type, "image/jpeg");
        let decoded = image::load_from_memory(&downscaled.bytes).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (64, 48));
        assert_eq!(whole.bytes, std::fs::read(&path).unwrap());
    }
}
