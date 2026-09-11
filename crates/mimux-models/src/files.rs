use std::{
    collections::{HashSet, VecDeque},
    fmt::{self, Debug, Formatter},
    path::{Path, PathBuf},
};

use fuzzy_matcher::{FuzzyMatcher as _, skim::SkimMatcherV2};
use thiserror::Error;

/// Maximum number of Unicode characters accepted in a file-search query.
pub const FILE_SEARCH_QUERY_CHARACTERS_MAX: usize = 256;
const UPLOAD_FILE_NAME_BYTES_MAX: usize = 255;

/// Maximum number of recent files retained for one terminal session.
pub const RECENT_FILES_MAX: usize = 30;

/// A non-empty file-search query with canonical internal whitespace.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct FileSearchQuery(String);

impl FileSearchQuery {
    pub fn try_new(query: impl AsRef<str>) -> Result<Self, FileSearchQueryError> {
        let query = query
            .as_ref()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if query.is_empty() {
            return Err(FileSearchQueryError::Empty);
        }
        if query.chars().count() > FILE_SEARCH_QUERY_CHARACTERS_MAX {
            return Err(FileSearchQueryError::TooLong {
                maximum: FILE_SEARCH_QUERY_CHARACTERS_MAX,
            });
        }

        Ok(Self(query))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    #[must_use]
    pub fn into_inner(self) -> String {
        self.0
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub enum FileSearchQueryError {
    #[error("file-search query must not be empty")]
    Empty,
    #[error("file-search query may contain at most {maximum} characters")]
    TooLong { maximum: usize },
}

/// Identifies which displayed part of a file-search result produced the match.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FileSearchMatchKind {
    ExactName,
    Name,
    Path,
}

impl FileSearchMatchKind {
    #[must_use]
    pub const fn precedence(self) -> u8 {
        match self {
            Self::ExactName => 2,
            Self::Name => 1,
            Self::Path => 0,
        }
    }
}

/// Score and character offsets produced by the canonical file-search matcher.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FileSearchMatch {
    kind: FileSearchMatchKind,
    score: i64,
    name_indices: Vec<usize>,
    location_indices: Vec<usize>,
}

impl FileSearchMatch {
    #[must_use]
    pub const fn kind(&self) -> FileSearchMatchKind {
        self.kind
    }

    #[must_use]
    pub const fn score(&self) -> i64 {
        self.score
    }

    #[must_use]
    pub fn name_indices(&self) -> &[usize] {
        &self.name_indices
    }

    #[must_use]
    pub fn location_indices(&self) -> &[usize] {
        &self.location_indices
    }
}

/// Performs deterministic, case-insensitive fuzzy matching for file paths.
pub struct FileSearchMatcher {
    matcher: SkimMatcherV2,
}

impl Default for FileSearchMatcher {
    fn default() -> Self {
        Self {
            matcher: SkimMatcherV2::default().ignore_case(),
        }
    }
}

impl FileSearchMatcher {
    /// Matches a basename first, then its root-relative path.
    #[must_use]
    pub fn match_path(
        &self,
        query: &FileSearchQuery,
        name: &str,
        relative_path: &str,
    ) -> Option<FileSearchMatch> {
        if name.to_lowercase() == query.as_str().to_lowercase() {
            return Some(FileSearchMatch {
                kind: FileSearchMatchKind::ExactName,
                score: 0,
                name_indices: (0..name.chars().count()).collect(),
                location_indices: Vec::new(),
            });
        }

        let normalized_name = normalized_match_candidate(name);
        if let Some((score, indices)) = self.matcher.fuzzy_indices(&normalized_name, query.as_str())
        {
            return Some(FileSearchMatch {
                kind: FileSearchMatchKind::Name,
                score,
                name_indices: visible_match_indices(&normalized_name, indices),
                location_indices: Vec::new(),
            });
        }

        let normalized_path = normalized_match_candidate(relative_path);
        let (score, indices) = self
            .matcher
            .fuzzy_indices(&normalized_path, query.as_str())?;
        let name_start = if relative_path.ends_with(name) {
            relative_path
                .chars()
                .count()
                .saturating_sub(name.chars().count())
        } else {
            relative_path.chars().count()
        };
        let visible_indices = visible_match_indices(&normalized_path, indices);
        let (location_indices, name_indices): (Vec<_>, Vec<_>) = visible_indices
            .into_iter()
            .partition(|index| *index < name_start);

        Some(FileSearchMatch {
            kind: FileSearchMatchKind::Path,
            score,
            name_indices: name_indices
                .into_iter()
                .map(|index| index - name_start)
                .collect(),
            location_indices,
        })
    }
}

fn normalized_match_candidate(candidate: &str) -> String {
    candidate
        .chars()
        .map(|character| match character {
            '/' | '\\' | '_' | '-' | '.' => ' ',
            _ => character,
        })
        .collect()
}

fn visible_match_indices(candidate: &str, indices: Vec<usize>) -> Vec<usize> {
    let characters = candidate.chars().collect::<Vec<_>>();
    indices
        .into_iter()
        .filter(|index| {
            characters
                .get(*index)
                .is_some_and(|character| !character.is_whitespace())
        })
        .collect()
}

/// Identifies one validated absolute file path discovered in terminal output.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct RecentFilePath(PathBuf);

impl RecentFilePath {
    pub fn try_new(path: impl Into<PathBuf>) -> Result<Self, RecentFilePathError> {
        let path = path.into();
        let is_linux_absolute = path.as_os_str().as_encoded_bytes().starts_with(b"/");
        if !path.is_absolute() && !is_linux_absolute {
            return Err(RecentFilePathError { path });
        }
        Ok(Self(path))
    }

    #[must_use]
    pub fn as_path(&self) -> &Path {
        &self.0
    }
}

impl std::fmt::Display for RecentFilePath {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.0.display())
    }
}

impl From<RecentFilePath> for PathBuf {
    fn from(path: RecentFilePath) -> Self {
        path.0
    }
}

#[derive(Clone, Debug, Error, Eq, PartialEq)]
#[error("recent file path must be absolute: {}", path.display())]
pub struct RecentFilePathError {
    path: PathBuf,
}

/// Newest-first, duplicate-free recent files for one logical terminal session.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct RecentFiles(VecDeque<RecentFilePath>);

impl RecentFiles {
    pub fn try_new(paths: Vec<RecentFilePath>) -> Result<Self, RecentFilesError> {
        if paths.len() > RECENT_FILES_MAX {
            return Err(RecentFilesError::TooMany {
                maximum: RECENT_FILES_MAX,
            });
        }
        let mut unique = HashSet::with_capacity(paths.len());
        if let Some(path) = paths
            .iter()
            .find(|path| !unique.insert((*path).clone()))
            .cloned()
        {
            return Err(RecentFilesError::Duplicate { path });
        }
        Ok(Self(paths.into()))
    }

    /// Records a path as most recent and reports whether the ordered snapshot changed.
    pub fn record(&mut self, path: RecentFilePath) -> bool {
        if self.0.front() == Some(&path) {
            return false;
        }
        self.0.retain(|existing| existing != &path);
        self.0.push_front(path);
        self.0.truncate(RECENT_FILES_MAX);
        true
    }

    #[must_use]
    pub fn iter(&self) -> impl ExactSizeIterator<Item = &RecentFilePath> {
        self.0.iter()
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum RecentFilesError {
    #[error("a terminal session may retain at most {maximum} recent files")]
    TooMany { maximum: usize },
    #[error("recent file list contains a duplicate path: {path}")]
    Duplicate { path: RecentFilePath },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UploadDirectoryPath(PathBuf);

impl UploadDirectoryPath {
    pub fn try_new(path: impl Into<PathBuf>) -> Result<Self, UploadDirectoryPathError> {
        let path = path.into();
        let is_linux_absolute = path.as_os_str().as_encoded_bytes().starts_with(b"/");
        if !path.is_absolute() && !is_linux_absolute {
            return Err(UploadDirectoryPathError { path });
        }

        Ok(Self(path))
    }

    #[must_use]
    pub fn as_path(&self) -> &Path {
        &self.0
    }
}

#[derive(Debug, Error, Eq, PartialEq)]
#[error("upload destination path must be absolute: {}", path.display())]
pub struct UploadDirectoryPathError {
    path: PathBuf,
}

impl UploadDirectoryPathError {
    #[must_use]
    pub fn into_path(self) -> PathBuf {
        self.path
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UploadFileName {
    file_name: String,
    extension_start: usize,
}

impl UploadFileName {
    pub const EXTENSIONS_ALLOWED: &'static [&'static str] = &[
        "txt", "md", "pdf", "png", "jpg", "jpeg", "webp", "zip", "tar", "gz", "gzip", "tgz", "rs",
        "toml", "json", "yaml", "yml",
    ];

    pub fn try_new(file_name: impl Into<String>) -> Result<Self, UploadFileNameError> {
        let file_name = file_name.into();
        validate_upload_file_name(&file_name)?;
        let extension_start = validate_upload_file_extension(&file_name)?;

        Ok(Self {
            file_name,
            extension_start,
        })
    }

    #[must_use]
    pub fn numbered(&self, number: u16) -> String {
        if number == 0 {
            return self.file_name.clone();
        }
        let (stem, extension) = self.file_name.split_at(self.extension_start);
        let suffix = format!(" ({number}){extension}");
        let mut end = stem.len().min(255 - suffix.len());
        while !stem.is_char_boundary(end) {
            end -= 1;
        }
        format!("{}{suffix}", &stem[..end])
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.file_name
    }
}

#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum UploadFileNameError {
    #[error("the upload filename is invalid: {file_name}")]
    Invalid { file_name: String },
    #[error("the upload filename extension is not allowed")]
    ExtensionNotAllowed { extension: Option<String> },
}

#[derive(Eq, PartialEq)]
pub struct UploadFileBytes(Vec<u8>);

impl UploadFileBytes {
    pub const SIZE_BYTES_MAX: usize = 100 * 1024 * 1024;
    pub const SIZE_BYTES_MAX_U64: u64 = Self::SIZE_BYTES_MAX as u64;

    pub fn try_new(bytes: Vec<u8>) -> Result<Self, UploadFileBytesError> {
        validate_upload_file_size(bytes.len())?;
        Ok(Self(bytes))
    }

    #[must_use]
    pub fn as_slice(&self) -> &[u8] {
        &self.0
    }

    #[must_use]
    pub fn size_bytes_u64(&self) -> u64 {
        u64::try_from(self.0.len()).unwrap_or(Self::SIZE_BYTES_MAX_U64)
    }
}

impl Debug for UploadFileBytes {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("UploadFileBytes")
            .field("size_bytes", &self.0.len())
            .finish()
    }
}

impl TryFrom<Vec<u8>> for UploadFileBytes {
    type Error = UploadFileBytesError;

    fn try_from(bytes: Vec<u8>) -> Result<Self, Self::Error> {
        Self::try_new(bytes)
    }
}

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
#[error("the upload exceeds the {max_size}-byte limit")]
pub struct UploadFileBytesError {
    pub max_size: u64,
}

#[derive(Debug, Default)]
pub struct UploadFileBytesBuilder {
    bytes: Vec<u8>,
}

impl UploadFileBytesBuilder {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn try_extend_from_slice(&mut self, bytes: &[u8]) -> Result<(), UploadFileBytesError> {
        if bytes.len() > UploadFileBytes::SIZE_BYTES_MAX.saturating_sub(self.bytes.len()) {
            return Err(upload_file_bytes_error());
        }

        self.bytes.extend_from_slice(bytes);
        Ok(())
    }

    #[must_use]
    pub fn finish(self) -> UploadFileBytes {
        UploadFileBytes(self.bytes)
    }
}

fn validate_upload_file_name(file_name: &str) -> Result<(), UploadFileNameError> {
    let is_invalid = file_name.is_empty()
        || matches!(file_name, "." | "..")
        || file_name.len() > UPLOAD_FILE_NAME_BYTES_MAX
        || file_name
            .chars()
            .any(|character| character.is_control() || matches!(character, '/' | '\\'));
    if is_invalid {
        return Err(UploadFileNameError::Invalid {
            file_name: file_name.to_owned(),
        });
    }

    Ok(())
}

fn validate_upload_file_extension(file_name: &str) -> Result<usize, UploadFileNameError> {
    let extension = Path::new(file_name)
        .extension()
        .and_then(|extension| extension.to_str());
    if let Some(extension) = extension
        && UploadFileName::EXTENSIONS_ALLOWED
            .iter()
            .any(|allowed| extension.eq_ignore_ascii_case(allowed))
    {
        return Ok(file_name.len() - extension.len() - 1);
    }

    Err(UploadFileNameError::ExtensionNotAllowed {
        extension: extension.map(str::to_owned),
    })
}

fn validate_upload_file_size(size: usize) -> Result<(), UploadFileBytesError> {
    if size > UploadFileBytes::SIZE_BYTES_MAX {
        return Err(upload_file_bytes_error());
    }

    Ok(())
}

const fn upload_file_bytes_error() -> UploadFileBytesError {
    UploadFileBytesError {
        max_size: UploadFileBytes::SIZE_BYTES_MAX_U64,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_file_paths_and_snapshots_revalidate_transport_input() {
        assert!(RecentFilePath::try_new("notes.md").is_err());
        let duplicate = RecentFilePath::try_new("/tmp/notes.md").unwrap();
        assert!(matches!(
            RecentFiles::try_new(vec![duplicate.clone(), duplicate]),
            Err(RecentFilesError::Duplicate { .. })
        ));
    }

    #[test]
    fn upload_directory_requires_an_absolute_path() {
        assert_eq!(
            UploadDirectoryPath::try_new("/srv/uploads")
                .unwrap()
                .as_path(),
            Path::new("/srv/uploads"),
        );
        assert_eq!(
            UploadDirectoryPath::try_new("srv/uploads"),
            Err(UploadDirectoryPathError {
                path: PathBuf::from("srv/uploads"),
            }),
        );
    }

    #[test]
    fn upload_filename_accepts_every_configured_extension_case_insensitively() {
        for extension in UploadFileName::EXTENSIONS_ALLOWED {
            assert!(UploadFileName::try_new(format!("upload.{extension}")).is_ok());
            assert!(
                UploadFileName::try_new(format!("upload.{}", extension.to_ascii_uppercase()))
                    .is_ok()
            );
        }
        assert!(UploadFileName::try_new("archive.tar.gz").is_ok());
    }

    #[test]
    fn upload_filename_exposes_the_enforced_extensions() {
        assert_eq!(
            UploadFileName::EXTENSIONS_ALLOWED,
            &[
                "txt", "md", "pdf", "png", "jpg", "jpeg", "webp", "zip", "tar", "gz", "gzip",
                "tgz", "rs", "toml", "json", "yaml", "yml",
            ],
        );
    }

    #[test]
    fn upload_filename_rejects_unlisted_and_extensionless_names() {
        for file_name in ["script.sh", "Makefile", ".env", "notes."] {
            assert!(matches!(
                UploadFileName::try_new(file_name),
                Err(UploadFileNameError::ExtensionNotAllowed { .. })
            ));
        }
    }

    #[test]
    fn upload_filename_preserves_unicode_and_spaces_but_rejects_unsafe_components() {
        assert!(UploadFileName::try_new("relatorio final.rs").is_ok());
        assert!(UploadFileName::try_new("anota\u{e7}\u{f5}es-voc\u{ea}.md").is_ok());

        for file_name in [
            "",
            ".",
            "..",
            "../escape.rs",
            "dir/file.rs",
            "dir\\file.rs",
            "bad\n.rs",
        ] {
            assert_eq!(
                UploadFileName::try_new(file_name),
                Err(UploadFileNameError::Invalid {
                    file_name: file_name.to_owned(),
                })
            );
        }
        assert!(matches!(
            UploadFileName::try_new(format!("{}.rs", "a".repeat(253))),
            Err(UploadFileNameError::Invalid { .. })
        ));
    }

    #[test]
    fn numbered_upload_names_preserve_extensions_and_fit_unicode_filename_limits() {
        let name = UploadFileName::try_new(format!("{}.md", "é".repeat(126))).unwrap();
        let numbered = name.numbered(999);
        assert!(numbered.len() <= 255);
        assert!(numbered.ends_with(" (999).md"));
        assert!(UploadFileName::try_new(numbered).is_ok());
        assert_eq!(name.numbered(0), name.as_str());
        assert_eq!(
            UploadFileName::try_new("archive.tar.gz")
                .unwrap()
                .numbered(1),
            "archive.tar (1).gz"
        );
    }

    #[test]
    fn upload_size_accepts_the_limit_and_rejects_one_byte_more() {
        assert_eq!(
            validate_upload_file_size(UploadFileBytes::SIZE_BYTES_MAX),
            Ok(())
        );
        assert_eq!(
            validate_upload_file_size(UploadFileBytes::SIZE_BYTES_MAX + 1),
            Err(upload_file_bytes_error())
        );
    }

    #[test]
    fn upload_bytes_builder_finishes_as_validated_bytes() {
        let mut builder = UploadFileBytesBuilder::new();
        builder.try_extend_from_slice(b"opaque ").unwrap();
        builder.try_extend_from_slice(b"bytes").unwrap();

        let bytes = builder.finish();

        assert_eq!(bytes.as_slice(), b"opaque bytes");
        assert_eq!(bytes.size_bytes_u64(), 12);
    }

    #[test]
    fn file_search_query_normalizes_whitespace_and_rejects_blank_input() {
        let query = FileSearchQuery::try_new("  my\t  query\n a  ").unwrap();

        assert_eq!(query.as_str(), "my query a");
        assert_eq!(
            FileSearchQuery::try_new(" \n\t "),
            Err(FileSearchQueryError::Empty),
        );
    }

    #[test]
    fn file_search_is_case_insensitive_and_prefers_exact_basenames() {
        let query = FileSearchQuery::try_new("MY FILE").unwrap();
        let engine = FileSearchMatcher::default();

        let search_match = engine
            .match_path(&query, "My File", "notes/My File")
            .unwrap();

        assert_eq!(search_match.kind(), FileSearchMatchKind::ExactName);
        assert_eq!(search_match.name_indices(), &[0, 1, 2, 3, 4, 5, 6]);
        assert!(search_match.location_indices().is_empty());
    }

    #[test]
    fn file_search_reports_highlights_for_name_and_relative_location() {
        let query = FileSearchQuery::try_new("src main").unwrap();
        let engine = FileSearchMatcher::default();

        let search_match = engine
            .match_path(&query, "main.rs", "src/bin/main.rs")
            .unwrap();

        assert_eq!(search_match.kind(), FileSearchMatchKind::Path);
        assert_eq!(search_match.location_indices(), &[0, 1, 2]);
        assert_eq!(search_match.name_indices(), &[0, 1, 2, 3]);
    }

    #[test]
    fn file_search_indices_are_unicode_character_offsets() {
        let query = FileSearchQuery::try_new("rv").unwrap();
        let engine = FileSearchMatcher::default();

        let search_match = engine
            .match_path(&query, "relatório-você.md", "relatório-você.md")
            .unwrap();

        assert_eq!(search_match.name_indices(), &[0, 10]);
    }
}
