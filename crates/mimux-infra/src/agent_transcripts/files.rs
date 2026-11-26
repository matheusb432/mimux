use std::{
    fs::{self, File},
    io::{self, BufRead as _, BufReader, Read as _, Seek as _, SeekFrom},
    path::Path,
    time::UNIX_EPOCH,
};

use anyhow::Context as _;
use mimux_application::agents::transcript_files::{
    DiscoveredTranscriptHome, TRANSCRIPT_FILES_LISTED_MAX, TRANSCRIPT_READ_BYTES_MAX,
    TranscriptFileEntry, TranscriptFileIdentity, TranscriptFilePath, TranscriptFileRole,
    TranscriptFiles, TranscriptHome, TranscriptHomeListing, TranscriptLinesRead,
    TranscriptSessionIndexRead,
};
use mimux_models::agents::{AgentHarness, transcripts::TranscriptSessionId};
use mimux_wire::agents::transcript_line::{
    ClaudeSubagentMeta, parse_claude_line, parse_claude_subagent_meta, parse_codex_line,
    parse_codex_session_index_line,
};

/// A line longer than this is skipped as unreadable rather than held in memory.
const TRANSCRIPT_LINE_BYTES_MAX: usize = 64 * 1024 * 1024;
const SUBAGENT_META_BYTES_MAX: u64 = 64 * 1024;
/// Bounds the entries a directory scan reads.
const DIRECTORY_ENTRIES_SCANNED_MAX: usize = 200_000;
const CLAUDE_HOME_PREFIX: &str = ".claude-";
const CODEX_HOME_PREFIX: &str = ".codex-";
const CLAUDE_PROJECTS_DIRECTORY: &str = "projects";
const CLAUDE_SUBAGENTS_DIRECTORY: &str = "subagents";
const CODEX_SESSIONS_DIRECTORY: &str = "sessions";
const CODEX_ARCHIVED_SESSIONS_DIRECTORY: &str = "archived_sessions";
const CODEX_SESSION_INDEX_FILE: &str = "session_index.jsonl";
const CODEX_ROLLOUT_PREFIX: &str = "rollout-";
const TRANSCRIPT_EXTENSION: &str = "jsonl";
const SUBAGENT_META_SUFFIX: &str = ".meta.json";
/// Codex names a rollout `rollout-<time>-<thread>`, and a thread ID is a UUID.
const CODEX_THREAD_ID_CHARS: usize = 36;
/// Codex keeps rollouts in `sessions/YYYY/MM/DD`, and moves archived ones straight into
/// `archived_sessions`.
const CODEX_SESSIONS_DEPTH: usize = 3;
const CODEX_ARCHIVED_SESSIONS_DEPTH: usize = 0;

/// Reads transcripts from this machine's filesystem, on Tokio's blocking threads; the index
/// runs one read at a time.
#[derive(Clone, Copy, Debug, Default)]
pub struct LocalTranscriptFiles;

impl TranscriptFiles for LocalTranscriptFiles {
    async fn discover_homes(
        &self,
        home_directory: &Path,
    ) -> anyhow::Result<Vec<DiscoveredTranscriptHome>> {
        let home_directory = home_directory.to_owned();
        blocking(move || discover_homes(&home_directory)).await
    }

    async fn list_files(&self, home: &TranscriptHome) -> anyhow::Result<TranscriptHomeListing> {
        let home = home.clone();
        blocking(move || list_files(&home)).await
    }

    async fn read_lines(
        &self,
        path: &TranscriptFilePath,
        harness: AgentHarness,
        offset: u64,
    ) -> anyhow::Result<TranscriptLinesRead> {
        let path = path.clone();
        blocking(move || {
            let parse = match harness {
                AgentHarness::ClaudeCode => parse_claude_line,
                AgentHarness::Codex => parse_codex_line,
            };
            let mut read = TranscriptLinesRead::default();
            let lines = read_complete_lines(path.as_path(), offset, |line| match line {
                Some(line) => match parse(line) {
                    Ok(line) => read.lines.push(line),
                    Err(_) => read.unreadable += 1,
                },
                None => read.unreadable += 1,
            })?;
            read.end_offset = lines.end_offset;
            Ok(read)
        })
        .await
    }

    async fn read_session_index(
        &self,
        path: &TranscriptFilePath,
        offset: u64,
    ) -> anyhow::Result<TranscriptSessionIndexRead> {
        let path = path.clone();
        blocking(move || {
            let mut read = TranscriptSessionIndexRead::default();
            let lines = read_complete_lines(path.as_path(), offset, |line| {
                match line.map(parse_codex_session_index_line) {
                    Some(Ok(entry)) => read.entries.push(entry),
                    Some(Err(_)) | None => read.unreadable += 1,
                }
            })?;
            read.end_offset = lines.end_offset;
            Ok(read)
        })
        .await
    }

    async fn read_subagent_meta(
        &self,
        path: &TranscriptFilePath,
    ) -> anyhow::Result<Option<ClaudeSubagentMeta>> {
        let path = path.clone();
        blocking(move || {
            let file = match File::open(path.as_path()) {
                Ok(file) => file,
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
                Err(error) => return Err(error).context("opening the subagent's meta file"),
            };
            let mut json = Vec::new();
            file.take(SUBAGENT_META_BYTES_MAX)
                .read_to_end(&mut json)
                .context("reading the subagent's meta file")?;
            Ok(parse_claude_subagent_meta(&json).ok())
        })
        .await
    }
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> anyhow::Result<T> + Send + 'static,
) -> anyhow::Result<T> {
    tokio::task::spawn_blocking(work)
        .await
        .context("the transcript read stopped")?
}

fn discover_homes(home_directory: &Path) -> anyhow::Result<Vec<DiscoveredTranscriptHome>> {
    let mut homes = Vec::new();
    for entry in read_directory(home_directory)? {
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let (harness, suffix, marker) = if let Some(suffix) = name.strip_prefix(CLAUDE_HOME_PREFIX)
        {
            (AgentHarness::ClaudeCode, suffix, CLAUDE_PROJECTS_DIRECTORY)
        } else if let Some(suffix) = name.strip_prefix(CODEX_HOME_PREFIX) {
            (AgentHarness::Codex, suffix, CODEX_SESSIONS_DIRECTORY)
        } else {
            continue;
        };
        let path = entry.path();
        if path.join(marker).is_dir() {
            homes.push(DiscoveredTranscriptHome {
                harness,
                suffix: suffix.to_owned(),
                path,
            });
        }
    }
    homes.sort_by(|left, right| left.path.cmp(&right.path));
    Ok(homes)
}

/// The directory's entries, none when it is missing, at most [`DIRECTORY_ENTRIES_SCANNED_MAX`].
fn read_directory(directory: &Path) -> anyhow::Result<Vec<fs::DirEntry>> {
    read_directory_bounded(directory).map(|(entries, _)| entries)
}

/// The directory's entries as [`read_directory`] reads them, and whether they are all of them.
fn read_directory_bounded(directory: &Path) -> anyhow::Result<(Vec<fs::DirEntry>, bool)> {
    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok((Vec::new(), true)),
        Err(error) => {
            return Err(error).with_context(|| format!("listing {}", directory.display()));
        }
    };
    let mut entries = entries.take(DIRECTORY_ENTRIES_SCANNED_MAX + 1);
    let read = entries
        .by_ref()
        .take(DIRECTORY_ENTRIES_SCANNED_MAX)
        .map(|entry| entry.with_context(|| format!("listing {}", directory.display())))
        .collect::<anyhow::Result<Vec<_>>>()?;
    let complete = entries.next().is_none();
    Ok((read, complete))
}

fn list_files(home: &TranscriptHome) -> anyhow::Result<TranscriptHomeListing> {
    let mut listing = Listing {
        home,
        entries: Vec::new(),
        complete: true,
    };
    match home.account.harness {
        AgentHarness::ClaudeCode => listing.claude()?,
        AgentHarness::Codex => listing.codex()?,
    }
    Ok(TranscriptHomeListing {
        complete: listing.complete && !listing.full(),
        files: listing.entries,
    })
}

struct Listing<'a> {
    home: &'a TranscriptHome,
    entries: Vec<TranscriptFileEntry>,
    /// Whether every directory was read whole.
    complete: bool,
}

impl Listing<'_> {
    fn full(&self) -> bool {
        self.entries.len() >= TRANSCRIPT_FILES_LISTED_MAX
    }

    fn read_directory(&mut self, directory: &Path) -> anyhow::Result<Vec<fs::DirEntry>> {
        let (entries, complete) = read_directory_bounded(directory)?;
        self.complete &= complete;
        Ok(entries)
    }

    /// Reads a directory below the home's own, which leaves the listing incomplete rather than
    /// failing the home when it cannot be read.
    fn read_subdirectory(&mut self, directory: &Path) -> Vec<fs::DirEntry> {
        self.read_directory(directory).unwrap_or_else(|error| {
            tracing::warn!(
                error = format!("{error:#}"),
                "a transcript directory is unreadable"
            );
            self.complete = false;
            Vec::new()
        })
    }

    fn claude(&mut self) -> anyhow::Result<()> {
        for project in self.read_directory(&self.home.path.join(CLAUDE_PROJECTS_DIRECTORY))? {
            let project = project.path();
            // Files beside the project directories, such as Syncthing's `.stignore`.
            if project.is_dir() {
                self.claude_project(&project);
            }
        }
        Ok(())
    }

    fn claude_project(&mut self, project: &Path) {
        for entry in self.read_subdirectory(project) {
            if self.full() {
                return;
            }
            let path = entry.path();
            if let Some(session) = transcript_stem(&path).and_then(session_id) {
                self.push(&path, TranscriptFileRole::ClaudeSession { session });
            } else if path.is_dir()
                && let Some(parent) = file_name(&path).and_then(session_id)
            {
                self.claude_subagents(&path, &parent);
            }
        }
    }

    fn claude_subagents(&mut self, session_directory: &Path, parent: &TranscriptSessionId) {
        for entry in self.read_subdirectory(&session_directory.join(CLAUDE_SUBAGENTS_DIRECTORY)) {
            if self.full() {
                return;
            }
            let path = entry.path();
            let Some(stem) = transcript_stem(&path) else {
                continue;
            };
            let Some(agent) = session_id(stem) else {
                continue;
            };
            let meta = path.with_file_name(format!("{stem}{SUBAGENT_META_SUFFIX}"));
            let meta = meta
                .is_file()
                .then(|| TranscriptFilePath::try_new(meta).ok())
                .flatten();
            self.push(
                &path,
                TranscriptFileRole::ClaudeSubagent {
                    parent: parent.clone(),
                    agent,
                    meta,
                },
            );
        }
    }

    fn codex(&mut self) -> anyhow::Result<()> {
        let index = self.home.path.join(CODEX_SESSION_INDEX_FILE);
        if index.is_file() {
            self.push(&index, TranscriptFileRole::CodexSessionIndex);
        }
        self.codex_rollouts(
            &self.home.path.join(CODEX_SESSIONS_DIRECTORY),
            CODEX_SESSIONS_DEPTH,
        )?;
        self.codex_rollouts(
            &self.home.path.join(CODEX_ARCHIVED_SESSIONS_DIRECTORY),
            CODEX_ARCHIVED_SESSIONS_DEPTH,
        )
    }

    /// Lists the rollouts `depth` directories below `directory`, one of the home's own.
    fn codex_rollouts(&mut self, directory: &Path, depth: usize) -> anyhow::Result<()> {
        let entries = self.read_directory(directory)?;
        self.codex_rollouts_in(entries, depth);
        Ok(())
    }

    /// Lists the rollouts `depth` directories below `entries`.
    fn codex_rollouts_in(&mut self, entries: Vec<fs::DirEntry>, depth: usize) {
        for entry in entries {
            if self.full() {
                return;
            }
            let path = entry.path();
            if depth > 0 && path.is_dir() {
                let entries = self.read_subdirectory(&path);
                self.codex_rollouts_in(entries, depth - 1);
            }
            if depth > 0 {
                continue;
            }
            let Some(stem) = transcript_stem(&path) else {
                continue;
            };
            if !stem.starts_with(CODEX_ROLLOUT_PREFIX) {
                continue;
            }
            let session = stem
                .len()
                .checked_sub(CODEX_THREAD_ID_CHARS)
                .and_then(|start| stem.get(start..))
                .and_then(session_id);
            self.push(&path, TranscriptFileRole::CodexRollout { session });
        }
    }

    /// Lists the file with its size and identity; one that vanished meanwhile is left out.
    fn push(&mut self, path: &Path, role: TranscriptFileRole) {
        let Ok(metadata) = fs::metadata(path) else {
            return;
        };
        let Ok(transcript_path) = TranscriptFilePath::try_new(path.to_owned()) else {
            return;
        };
        if !metadata.is_file() {
            return;
        }
        let modified_at_ns = metadata
            .modified()
            .ok()
            .and_then(|modified| modified.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |since| {
                i64::try_from(since.as_nanos()).unwrap_or(i64::MAX)
            });
        self.entries.push(TranscriptFileEntry {
            path: transcript_path,
            account: self.home.account.clone(),
            role,
            size: metadata.len(),
            identity: identity(&metadata),
            modified_at_ns,
        });
    }
}

#[cfg(unix)]
fn identity(metadata: &fs::Metadata) -> TranscriptFileIdentity {
    use std::os::unix::fs::MetadataExt as _;

    TranscriptFileIdentity {
        inode: metadata.ino(),
    }
}

/// Windows exposes no stable file index through the standard library, so the creation time
/// stands in for it.
#[cfg(not(unix))]
fn identity(metadata: &fs::Metadata) -> TranscriptFileIdentity {
    let created = metadata
        .created()
        .ok()
        .and_then(|created| created.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |since| {
            u64::try_from(since.as_nanos()).unwrap_or(u64::MAX)
        });
    TranscriptFileIdentity { inode: created }
}

fn file_name(path: &Path) -> Option<&str> {
    path.file_name()?.to_str()
}

/// The name of a `.jsonl` file without its extension.
fn transcript_stem(path: &Path) -> Option<&str> {
    (path.extension()? == TRANSCRIPT_EXTENSION).then_some(())?;
    path.file_stem()?.to_str()
}

fn session_id(text: &str) -> Option<TranscriptSessionId> {
    TranscriptSessionId::try_new(text.to_owned()).ok()
}

struct CompleteLines {
    end_offset: u64,
}

/// Hands each complete line after `offset` to `each`, without its line ending, or `None` for a
/// line longer than [`TRANSCRIPT_LINE_BYTES_MAX`]; blank lines are skipped. Stops at the end of
/// the last complete line once [`TRANSCRIPT_READ_BYTES_MAX`] bytes are read, and before a final
/// line without its newline.
fn read_complete_lines(
    path: &Path,
    offset: u64,
    mut each: impl FnMut(Option<&[u8]>),
) -> anyhow::Result<CompleteLines> {
    let mut file = File::open(path).context("opening the transcript")?;
    file.seek(SeekFrom::Start(offset))
        .context("seeking in the transcript")?;
    let mut reader = BufReader::with_capacity(256 * 1024, file);
    let mut line = Vec::new();
    let mut oversized = false;
    let mut line_bytes: u64 = 0;
    let mut complete_bytes: u64 = 0;
    // Each iteration consumes buffered bytes, so the loop ends at the end of the file or the
    // read bound.
    while complete_bytes < TRANSCRIPT_READ_BYTES_MAX {
        let buffer = reader.fill_buf().context("reading the transcript")?;
        if buffer.is_empty() {
            break;
        }
        let (part, newline) = match buffer.iter().position(|byte| *byte == b'\n') {
            Some(end) => (&buffer[..end], true),
            None => (buffer, false),
        };
        if !oversized && line.len() + part.len() > TRANSCRIPT_LINE_BYTES_MAX {
            oversized = true;
            line = Vec::new();
        }
        if !oversized {
            line.extend_from_slice(part);
        }
        let consumed = part.len() + usize::from(newline);
        reader.consume(consumed);
        line_bytes += consumed as u64;
        if newline {
            let text = line.strip_suffix(b"\r").unwrap_or(&line);
            if oversized {
                each(None);
            } else if !text.iter().all(u8::is_ascii_whitespace) {
                each(Some(text));
            }
            complete_bytes += line_bytes;
            line_bytes = 0;
            line.clear();
            oversized = false;
        }
    }
    Ok(CompleteLines {
        end_offset: offset + complete_bytes,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use super::*;

    fn lines_after(content: &[u8], offset: u64) -> (Vec<String>, u64) {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("t.jsonl");
        fs::write(&path, content).unwrap();
        let mut lines = Vec::new();
        let read = read_complete_lines(&path, offset, |line| {
            lines.push(line.map_or("<long>".to_owned(), |line| {
                String::from_utf8(line.to_vec()).unwrap()
            }));
        })
        .unwrap();
        (lines, read.end_offset)
    }

    #[test]
    fn complete_lines_are_read_and_a_trailing_partial_line_is_left() {
        assert_eq!(
            lines_after(b"a\r\n\nb\npart", 0),
            (vec!["a".to_owned(), "b".to_owned()], 6)
        );
        assert_eq!(lines_after(b"a\nb\n", 2), (vec!["b".to_owned()], 4));
        assert_eq!(lines_after(b"part", 0), (vec![], 0));
    }

    #[cfg(unix)]
    #[test]
    fn an_unreadable_project_leaves_the_listing_incomplete_and_lists_the_rest() {
        use std::os::unix::fs::PermissionsExt as _;

        let home = tempfile::tempdir().unwrap();
        let projects = home.path().join(CLAUDE_PROJECTS_DIRECTORY);
        let readable = projects.join("-work-orchard");
        let unreadable = projects.join("-work-locked");
        fs::create_dir_all(&readable).unwrap();
        fs::create_dir_all(&unreadable).unwrap();
        fs::write(readable.join("session-a.jsonl"), "{}\n").unwrap();
        fs::set_permissions(&unreadable, fs::Permissions::from_mode(0o000)).unwrap();
        let readable_anyway = fs::read_dir(&unreadable).is_ok();
        let listing = list_files(&TranscriptHome {
            account: mimux_models::agents::transcripts::TranscriptAccount {
                harness: AgentHarness::ClaudeCode,
                name: mimux_models::claude_usage::ClaudeAccountName::try_new("main".to_owned())
                    .unwrap(),
            },
            path: home.path().to_owned(),
        });
        fs::set_permissions(&unreadable, fs::Permissions::from_mode(0o755)).unwrap();
        if readable_anyway {
            // Permissions do not hold back a privileged user.
            return;
        }

        let listing = listing.unwrap();
        assert!(!listing.complete);
        assert_eq!(
            listing
                .files
                .iter()
                .map(|file| file.path.as_path().to_owned())
                .collect::<Vec<_>>(),
            [readable.join("session-a.jsonl")]
        );
    }
}
