use std::{
    collections::{HashSet, VecDeque},
    fmt::{self, Debug, Formatter},
    path::{Component, Path, PathBuf},
};

use fuzzy_matcher::skim::SkimMatcherV2;
use thiserror::Error;

pub mod file_name_index;
pub mod upload_session;

/// A UTF-8 absolute host path received from a file request.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AbsoluteFilePath(String);

impl AbsoluteFilePath {
    pub fn try_new(value: String) -> Result<Self, AbsoluteFilePathError> {
        if !Path::new(&value).is_absolute() {
            return Err(AbsoluteFilePathError { path: value });
        }
        Ok(Self(value))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    #[must_use]
    pub fn as_path(&self) -> &Path {
        Path::new(&self.0)
    }

    #[must_use]
    pub fn into_inner(self) -> String {
        self.0
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Error)]
#[error("path must be absolute: {path}")]
pub struct AbsoluteFilePathError {
    pub path: String,
}

/// An absolute directory request path; its current metadata is checked when opened.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AbsoluteDirectoryPath(AbsoluteFilePath);

impl AbsoluteDirectoryPath {
    pub fn try_new(value: String) -> Result<Self, AbsoluteDirectoryPathError> {
        AbsoluteFilePath::try_new(value)
            .map(Self)
            .map_err(|error| AbsoluteDirectoryPathError { path: error.path })
    }

    #[must_use]
    pub fn as_path(&self) -> &Path {
        self.0.as_path()
    }

    #[must_use]
    pub fn into_inner(self) -> String {
        self.0.into_inner()
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Error)]
#[error("directory path must be absolute: {path}")]
pub struct AbsoluteDirectoryPathError {
    pub path: String,
}

/// An absolute host path whose storage is transferred by its caller.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AbsolutePath(PathBuf);

impl AbsolutePath {
    pub fn try_new(value: PathBuf) -> Result<Self, AbsolutePathError> {
        if !value.is_absolute() {
            return Err(AbsolutePathError { path: value });
        }
        Ok(Self(value))
    }

    #[must_use]
    pub fn as_path(&self) -> &Path {
        &self.0
    }

    #[must_use]
    pub fn into_inner(self) -> PathBuf {
        self.0
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Error)]
#[error("path must be absolute: {path:?}")]
pub struct AbsolutePathError {
    pub path: PathBuf,
}

/// The end of a file's path: one or more plain names, without a root or traversal components,
/// which a search beneath a folder matches against the last components of each file's path.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FilePathSuffix(PathBuf);

impl FilePathSuffix {
    pub fn try_new(value: PathBuf) -> Result<Self, FilePathSuffixError> {
        let mut components = value.components().peekable();
        let is_plain = components.peek().is_some()
            && components.all(|component| matches!(component, Component::Normal(_)));
        if !is_plain {
            return Err(FilePathSuffixError { path: value });
        }
        Ok(Self(value))
    }

    #[must_use]
    pub fn as_path(&self) -> &Path {
        &self.0
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Error)]
#[error("a file path suffix holds only plain names: {path:?}")]
pub struct FilePathSuffixError {
    pub path: PathBuf,
}

/// A decoded file path within a preview directory, without traversal components.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FilePreviewPath(String);

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
#[error("the preview path must stay within its directory")]
pub struct FilePreviewPathError;

impl FilePreviewPath {
    pub fn parse(path: String) -> Result<Self, FilePreviewPathError> {
        if path.is_empty()
            || path.len() > 4096
            || path.contains(['\\', '\0'])
            || Path::new(&path)
                .components()
                .any(|component| !matches!(component, std::path::Component::Normal(_)))
        {
            return Err(FilePreviewPathError);
        }
        Ok(Self(path))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Names the content a read saw by the file's modification time and size, so a later read can
/// answer that the file is unchanged without sending it again. Clients treat it as opaque.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct FileVersion(String);

/// The longest version a client may send back; versions this server issues stay well below it.
pub const FILE_VERSION_BYTES_MAX: usize = 64;

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
#[error("the file version is empty or too long")]
pub struct FileVersionError;

impl FileVersion {
    #[must_use]
    pub fn from_modified(modified_since_epoch: std::time::Duration, size_bytes: u64) -> Self {
        Self(format!(
            "{:x}.{:x}-{size_bytes:x}",
            modified_since_epoch.as_secs(),
            modified_since_epoch.subsec_nanos()
        ))
    }

    pub fn try_new(value: String) -> Result<Self, FileVersionError> {
        if value.is_empty() || value.len() > FILE_VERSION_BYTES_MAX {
            return Err(FileVersionError);
        }
        Ok(Self(value))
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

/// Maximum number of Unicode characters accepted in a file-search query.
pub const FILE_SEARCH_QUERY_CHARACTERS_MAX: usize = 256;
const UPLOAD_FILE_NAME_BYTES_MAX: usize = 255;

/// Maximum number of recent files retained for one terminal session.
pub const RECENT_FILES_MAX: usize = 30;

/// A non-empty file-search query with canonical internal whitespace.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct FileSearchQuery(String);

impl FileSearchQuery {
    pub fn try_new(mut query: String) -> Result<Self, FileSearchQueryError> {
        let mut previous_whitespace = true;
        query.retain(|character| {
            let whitespace = character.is_whitespace();
            let keep = !whitespace || !previous_whitespace;
            previous_whitespace = whitespace;
            keep
        });
        crate::text::trim(&mut query);
        if query.is_empty() {
            return Err(FileSearchQueryError::Empty);
        }
        if query.chars().count() > FILE_SEARCH_QUERY_CHARACTERS_MAX {
            return Err(FileSearchQueryError::TooLong {
                maximum: FILE_SEARCH_QUERY_CHARACTERS_MAX,
            });
        }

        let mut position = 0;
        while position < query.len() {
            let character = query[position..].chars().next().unwrap_or(' ');
            if character.is_whitespace() && character != ' ' {
                query.replace_range(position..position + character.len_utf8(), " ");
                position += 1;
            } else {
                position += character.len_utf8();
            }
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

/// Match precedence and score without display-only character offsets.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FileSearchRank {
    kind: FileSearchMatchKind,
    score: i64,
}

impl FileSearchRank {
    #[must_use]
    pub const fn kind(&self) -> FileSearchMatchKind {
        self.kind
    }

    #[must_use]
    pub const fn score(&self) -> i64 {
        self.score
    }
}

/// Score and character offsets produced by the canonical file-search matcher.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FileSearchMatch {
    rank: FileSearchRank,
    name_indices: Vec<usize>,
    location_indices: Vec<usize>,
}

impl FileSearchMatch {
    #[must_use]
    pub const fn kind(&self) -> FileSearchMatchKind {
        self.rank.kind()
    }

    #[must_use]
    pub const fn score(&self) -> i64 {
        self.rank.score()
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
    /// Ranks a path without computing character offsets for highlighting.
    #[must_use]
    pub fn rank_path(
        &self,
        query: &FileSearchQuery,
        name: &str,
        relative_path: &str,
    ) -> Option<FileSearchRank> {
        self.match_path_with_indices(query, name, relative_path, false)
            .map(|matched| matched.rank)
    }

    /// Matches a basename first, then its root-relative path.
    #[must_use]
    pub fn match_path(
        &self,
        query: &FileSearchQuery,
        name: &str,
        relative_path: &str,
    ) -> Option<FileSearchMatch> {
        self.match_path_with_indices(query, name, relative_path, true)
    }

    fn match_path_with_indices(
        &self,
        query: &FileSearchQuery,
        name: &str,
        relative_path: &str,
        with_indices: bool,
    ) -> Option<FileSearchMatch> {
        if name.to_lowercase() == query.as_str().to_lowercase() {
            return Some(FileSearchMatch {
                rank: FileSearchRank {
                    kind: FileSearchMatchKind::ExactName,
                    score: 0,
                },
                name_indices: if with_indices {
                    (0..name.chars().count()).collect()
                } else {
                    Vec::new()
                },
                location_indices: Vec::new(),
            });
        }

        let normalized_name = normalized_match_candidate(name);
        if let Some((score, indices)) =
            self.matcher
                .fuzzy(&normalized_name, query.as_str(), with_indices)
        {
            return Some(FileSearchMatch {
                rank: FileSearchRank {
                    kind: FileSearchMatchKind::Name,
                    score,
                },
                name_indices: visible_match_indices(&normalized_name, indices),
                location_indices: Vec::new(),
            });
        }

        let normalized_path = normalized_match_candidate(relative_path);
        let (score, indices) =
            self.matcher
                .fuzzy(&normalized_path, query.as_str(), with_indices)?;
        let name_start = if !with_indices {
            0
        } else if relative_path.ends_with(name) {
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
            rank: FileSearchRank {
                kind: FileSearchMatchKind::Path,
                score,
            },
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
    if indices.is_empty() {
        return indices;
    }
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
    pub fn try_new(path: PathBuf) -> Result<Self, RecentFilePathError> {
        if !crate::host_path::is_absolute(&path) {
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
        if let Some(path) = paths.iter().find(|path| !unique.insert(*path)).cloned() {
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

    /// Records newer paths, given newest first, on top of this history.
    pub fn record_newest_first(&mut self, newer: &Self) {
        for path in newer.0.iter().rev() {
            self.record(path.clone());
        }
    }

    /// The fewest paths, newest first, whose recording on `previous` produces this history, or
    /// `None` when recording cannot produce it, such as after a prune.
    #[must_use]
    pub fn recorded_since(&self, previous: &Self) -> Option<Self> {
        (0..=self.0.len()).find_map(|count| {
            let newer = Self(self.0.iter().take(count).cloned().collect());
            let mut replayed = previous.clone();
            replayed.record_newest_first(&newer);
            (replayed == *self).then_some(newer)
        })
    }

    pub fn iter(&self) -> impl ExactSizeIterator<Item = &RecentFilePath> {
        self.0.iter()
    }

    /// Removes paths that no longer belong in this session's quick-read history.
    pub fn retain(&mut self, mut allowed: impl FnMut(&RecentFilePath) -> bool) {
        self.0.retain(|path| allowed(path));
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
    pub fn try_new(path: PathBuf) -> Result<Self, UploadDirectoryPathError> {
        if !crate::host_path::is_absolute(&path) {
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
    extension_start_bytes: Option<usize>,
}

impl UploadFileName {
    pub fn try_new(file_name: String) -> Result<Self, UploadFileNameError> {
        validate_upload_file_name(&file_name)?;
        let extension_start_bytes = file_name
            .rfind('.')
            .filter(|index| *index > 0 && *index + 1 < file_name.len());

        Ok(Self {
            file_name,
            extension_start_bytes,
        })
    }

    #[must_use]
    pub fn numbered(&self, number: u16) -> String {
        if number == 0 {
            return self.file_name.clone();
        }
        let suffix = format!(" ({number})");
        let (stem, extension) = self
            .extension_start_bytes
            .filter(|extension_start_bytes| {
                self.file_name.len() - extension_start_bytes + suffix.len()
                    <= UPLOAD_FILE_NAME_BYTES_MAX
            })
            .map_or((self.file_name.as_str(), ""), |extension_start_bytes| {
                self.file_name.split_at(extension_start_bytes)
            });
        let mut end = stem
            .len()
            .min(UPLOAD_FILE_NAME_BYTES_MAX - suffix.len() - extension.len());
        while !stem.is_char_boundary(end) {
            end -= 1;
        }
        format!("{}{suffix}{extension}", &stem[..end])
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
    pub fn into_inner(self) -> Vec<u8> {
        self.0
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
            .any(|character| character.is_control() || matches!(character, '/' | '\\'))
        || (cfg!(windows) && !is_windows_file_name(file_name));
    if is_invalid {
        return Err(UploadFileNameError::Invalid {
            file_name: file_name.to_owned(),
        });
    }

    Ok(())
}

// Reject Windows device names and alternate data streams before joining an upload destination.
fn is_windows_file_name(file_name: &str) -> bool {
    let stem = file_name
        .split('.')
        .next()
        .unwrap_or(file_name)
        .trim_end()
        .to_ascii_uppercase();
    let is_device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.as_bytes()[3].is_ascii_digit());
    !is_device
        && !file_name.contains(['<', '>', ':', '"', '|', '?', '*'])
        && !file_name.ends_with(['.', ' '])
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
    #[test]
    fn windows_file_names_exclude_streams_devices_and_trailing_dots() {
        use super::is_windows_file_name;

        for name in [
            "C:payload.dll",
            "notes.txt:stream",
            "a|b",
            "CON",
            "nul.txt",
            "COM1",
            "notes.",
        ] {
            assert!(!is_windows_file_name(name), "{name}");
        }
        for name in [
            "notes.txt",
            "console.log",
            "COM.txt",
            "report (1).pdf",
            ".env",
        ] {
            assert!(is_windows_file_name(name), "{name}");
        }
    }

    #[test]
    fn preview_paths_reject_directory_escape_and_keep_file_names() {
        use super::FilePreviewPath;

        for path in [
            "",
            "/outside.html",
            "../outside.html",
            "docs/../../outside.html",
            ".",
            "docs\\outside.html",
            "bad\0.html",
        ] {
            assert!(FilePreviewPath::parse(path.to_owned()).is_err(), "{path:?}");
        }
        assert!(FilePreviewPath::parse("x".repeat(4097)).is_err());
        for path in [
            "chapter.html",
            "docs/chapter.html",
            "review + # ?.html",
            "café.html",
        ] {
            assert_eq!(
                FilePreviewPath::parse(path.to_owned()).unwrap().as_str(),
                path
            );
        }
    }

    use super::*;

    #[test]
    fn recent_file_paths_and_snapshots_revalidate_transport_input() {
        assert!(RecentFilePath::try_new("notes.md".into()).is_err());
        let duplicate = RecentFilePath::try_new("/tmp/notes.md".into()).unwrap();
        assert!(matches!(
            RecentFiles::try_new(vec![duplicate.clone(), duplicate]),
            Err(RecentFilesError::Duplicate { .. })
        ));
    }

    fn recent_files(names: &[&str]) -> RecentFiles {
        RecentFiles::try_new(
            names
                .iter()
                .map(|name| RecentFilePath::try_new(format!("/srv/{name}").into()).unwrap())
                .collect(),
        )
        .unwrap()
    }

    #[test]
    fn recorded_paths_describe_a_history_that_only_gained_paths() {
        let previous = recent_files(&["c", "b", "a"]);

        for (current, recorded) in [
            (&["c", "b", "a"][..], &[][..]),
            (&["d", "c", "b", "a"], &["d"]),
            (&["b", "c", "a"], &["b"]),
            (&["e", "a", "c", "b"], &["e", "a"]),
        ] {
            let current = recent_files(current);
            let recorded_paths = current.recorded_since(&previous).unwrap();
            assert_eq!(recorded_paths, recent_files(recorded));
            let mut replayed = previous.clone();
            replayed.record_newest_first(&recorded_paths);
            assert_eq!(replayed, current);
        }
    }

    #[test]
    fn a_history_that_lost_paths_is_not_recorded_since() {
        let previous = recent_files(&["c", "b", "a"]);

        assert_eq!(recent_files(&["c", "a"]).recorded_since(&previous), None);
        assert_eq!(recent_files(&["d", "c"]).recorded_since(&previous), None);
    }

    #[test]
    fn recording_past_the_limit_drops_the_oldest_paths() {
        let names = (0..RECENT_FILES_MAX)
            .map(|index| index.to_string())
            .collect::<Vec<_>>();
        let previous = recent_files(&names.iter().map(String::as_str).collect::<Vec<_>>());
        let mut current = previous.clone();
        current.record(RecentFilePath::try_new("/srv/new".into()).unwrap());

        assert_eq!(
            current.recorded_since(&previous),
            Some(recent_files(&["new"]))
        );
    }

    #[test]
    fn upload_directory_requires_an_absolute_path() {
        assert_eq!(
            UploadDirectoryPath::try_new("/srv/uploads".into())
                .unwrap()
                .as_path(),
            Path::new("/srv/uploads"),
        );
        assert_eq!(
            UploadDirectoryPath::try_new("srv/uploads".into()),
            Err(UploadDirectoryPathError {
                path: PathBuf::from("srv/uploads"),
            }),
        );
    }

    #[test]
    fn file_path_suffixes_hold_only_plain_names() {
        for suffix in ["schema.sql", "db/updates/schema.sql"] {
            assert!(FilePathSuffix::try_new(suffix.into()).is_ok(), "{suffix}");
        }
        for suffix in [
            "",
            "/db/schema.sql",
            "./schema.sql",
            "../schema.sql",
            "db/../x",
        ] {
            assert!(FilePathSuffix::try_new(suffix.into()).is_err(), "{suffix}");
        }
    }

    #[test]
    fn upload_filename_accepts_any_safe_file_type() {
        for file_name in [
            "video.MOV",
            "video.mp4",
            "script.sh",
            "Makefile",
            ".env",
            "archive.tar.gz",
        ] {
            assert_eq!(
                UploadFileName::try_new(file_name.to_owned())
                    .unwrap()
                    .as_str(),
                file_name
            );
        }
        assert_eq!(
            UploadFileName::try_new("notes.".to_owned()).is_ok(),
            !cfg!(windows)
        );
    }

    #[test]
    fn upload_filename_preserves_unicode_and_spaces_but_rejects_unsafe_components() {
        assert!(UploadFileName::try_new("relatorio final.rs".to_owned()).is_ok());
        assert!(UploadFileName::try_new("anota\u{e7}\u{f5}es-voc\u{ea}.md".to_owned()).is_ok());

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
                UploadFileName::try_new(file_name.to_owned()),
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
            UploadFileName::try_new("archive.tar.gz".to_owned())
                .unwrap()
                .numbered(1),
            "archive.tar (1).gz"
        );
        assert_eq!(
            UploadFileName::try_new("Makefile".to_owned())
                .unwrap()
                .numbered(1),
            "Makefile (1)"
        );
        assert_eq!(
            UploadFileName::try_new(".env".to_owned())
                .unwrap()
                .numbered(1),
            ".env (1)"
        );
        let long_extension = UploadFileName::try_new(format!("a.{}", "é".repeat(126))).unwrap();
        let numbered = long_extension.numbered(999);
        assert!(numbered.len() <= UPLOAD_FILE_NAME_BYTES_MAX);
        assert!(numbered.ends_with(" (999)"));
        assert!(UploadFileName::try_new(numbered).is_ok());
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
        let query = FileSearchQuery::try_new("  my\t  query\n a  ".to_owned()).unwrap();

        assert_eq!(query.as_str(), "my query a");
        assert_eq!(
            FileSearchQuery::try_new(" \n\t ".to_owned()),
            Err(FileSearchQueryError::Empty),
        );
    }

    #[test]
    fn file_search_is_case_insensitive_and_prefers_exact_basenames() {
        let query = FileSearchQuery::try_new("MY FILE".to_owned()).unwrap();
        let engine = FileSearchMatcher::default();

        let search_match = engine
            .match_path(&query, "My File", "notes/My File")
            .unwrap();

        assert_eq!(search_match.kind(), FileSearchMatchKind::ExactName);
        assert_eq!(search_match.name_indices(), &[0, 1, 2, 3, 4, 5, 6]);
        assert_eq!(search_match.location_indices(), []);
    }

    #[test]
    fn file_search_reports_highlights_for_name_and_relative_location() {
        let query = FileSearchQuery::try_new("src main".to_owned()).unwrap();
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
        let query = FileSearchQuery::try_new("rv".to_owned()).unwrap();
        let engine = FileSearchMatcher::default();

        let search_match = engine
            .match_path(&query, "relatório-você.md", "relatório-você.md")
            .unwrap();

        assert_eq!(search_match.name_indices(), &[0, 10]);
    }

    #[test]
    fn ranking_without_highlights_preserves_matches_and_scores() {
        let engine = FileSearchMatcher::default();
        for query in [
            "MY FILE",
            "src main",
            "rv",
            "資料",
            "i\u{307}stanbul.txt",
            "ος",
            "work file",
            "src work",
            "notes",
            "missing",
            "n l",
        ] {
            let query = FileSearchQuery::try_new(query.to_owned()).unwrap();
            for (name, path) in [
                ("My File", "notes/My File"),
                ("main.rs", "src/bin/main.rs"),
                ("relatório-você.md", "relatório-você.md"),
                ("資料.rs", "src/資料.rs"),
                ("İstanbul.txt", "notes/İstanbul.txt"),
                ("ΟΣ", "notes/ΟΣ"),
                ("work_file-name.rs", "src/deep/work_file-name.rs"),
                ("notes.txt", "another/location"),
            ] {
                assert_eq!(
                    engine
                        .rank_path(&query, name, path)
                        .map(|rank| (rank.kind(), rank.score())),
                    engine
                        .match_path(&query, name, path)
                        .map(|matched| (matched.kind(), matched.score())),
                    "query {query:?}, name {name:?}, path {path:?}",
                );
            }
        }
    }
}
