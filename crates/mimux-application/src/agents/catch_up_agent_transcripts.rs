use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    time::Instant,
};

use mimux_models::agents::transcripts::{
    TranscriptDigest, TranscriptDigestState, TranscriptFacts, TranscriptTokenAccounting,
};

use crate::agents::{
    transcript_files::{
        TranscriptFileEntry, TranscriptFilePath, TranscriptFileRole, TranscriptFiles,
        TranscriptHomeSources, resolve_transcript_homes,
    },
    transcript_index_store::{
        TranscriptFileCursor, TranscriptIndexStore, TranscriptPass, TranscriptSessionIndexPass,
        TranscriptSessionLink,
    },
};

/// Bounds the failures a pass reports.
const TRANSCRIPT_FAILURES_REPORTED_MAX: usize = 8;

#[derive(Debug)]
pub struct CatchUpAgentTranscripts<'a> {
    pub homes: &'a TranscriptHomeSources,
    /// The pass reads no further chunk after this instant.
    pub deadline: Instant,
    /// The pass reads no further chunk once it has read this many bytes.
    pub bytes_max: u64,
}

/// A home or file the pass could not read, which a later pass tries again.
#[derive(Debug)]
pub struct TranscriptReadFailure {
    pub path: PathBuf,
    pub error: anyhow::Error,
}

#[derive(Debug, Default)]
pub struct CaughtUpAgentTranscripts {
    /// Files the pass's time or byte budget left bytes in, and those bytes, which a later pass
    /// reads. A trailing line still being written and a file that failed to read are not pending.
    pub files_pending: u64,
    pub bytes_pending: u64,
    /// Indexed files their homes no longer hold, forgotten.
    pub files_removed: u64,
    /// Indexed files moved to their home's new account name.
    pub files_moved: u64,
    pub bytes_read: u64,
    pub unreadable_lines: u64,
    /// The first few of the `failed` homes and files.
    pub failures: Vec<TranscriptReadFailure>,
    pub failed: u64,
}

impl CaughtUpAgentTranscripts {
    fn leave_pending(&mut self, bytes: u64) {
        if bytes > 0 {
            self.files_pending += 1;
            self.bytes_pending += bytes;
        }
    }

    fn fail(&mut self, path: PathBuf, error: anyhow::Error) {
        self.failed += 1;
        if self.failures.len() < TRANSCRIPT_FAILURES_REPORTED_MAX {
            self.failures.push(TranscriptReadFailure { path, error });
        }
    }
}

/// Where reading a listed file starts.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum TranscriptFileStart {
    /// After the bytes already read from the same file.
    Resume(u64),
    /// From the beginning, after forgetting what was read from the path: the file shrank or
    /// another file took its path.
    Reindex,
}

impl TranscriptFileStart {
    const fn offset(self) -> u64 {
        match self {
            Self::Resume(offset) => offset,
            Self::Reindex => 0,
        }
    }
}

/// Where a pass starts reading `entry`, or none when nothing was added since it was read.
fn plan_file(
    entry: &TranscriptFileEntry,
    cursor: Option<&TranscriptFileCursor>,
) -> Option<TranscriptFileStart> {
    match cursor {
        None if entry.size == 0 => None,
        None => Some(TranscriptFileStart::Resume(0)),
        Some(cursor) if cursor.identity != entry.identity || entry.size < cursor.offset => {
            Some(TranscriptFileStart::Reindex)
        }
        Some(cursor) if entry.size == cursor.offset => None,
        Some(cursor) => Some(TranscriptFileStart::Resume(cursor.offset)),
    }
}

/// The files a pass reads, in its order: session indexes first, since they are small and name
/// the sessions, then the most recently modified first, so recent sessions are indexed first.
fn plan_files(
    entries: Vec<TranscriptFileEntry>,
    cursors: &HashMap<TranscriptFilePath, TranscriptFileCursor>,
) -> Vec<(TranscriptFileEntry, TranscriptFileStart)> {
    let mut plans: Vec<_> = entries
        .into_iter()
        .filter_map(|entry| plan_file(&entry, cursors.get(&entry.path)).map(|start| (entry, start)))
        .collect();
    plans.sort_by_key(|(entry, _)| {
        (
            !matches!(entry.role, TranscriptFileRole::CodexSessionIndex),
            std::cmp::Reverse(entry.modified_at_ns),
        )
    });
    plans
}

/// The session a transcript records and its parent: a Claude subagent's from its path, since
/// its records name the parent's session, and a rollout's from its records, else its name.
fn session_link(role: &TranscriptFileRole, facts: &TranscriptFacts) -> TranscriptSessionLink {
    match role {
        TranscriptFileRole::ClaudeSession { session } => TranscriptSessionLink {
            session: Some(session.clone()),
            parent: facts.parent_session_id.clone(),
        },
        TranscriptFileRole::ClaudeSubagent { parent, agent, .. } => TranscriptSessionLink {
            session: Some(agent.clone()),
            parent: Some(parent.clone()),
        },
        TranscriptFileRole::CodexRollout { session } => TranscriptSessionLink {
            session: facts.session_id.clone().or_else(|| session.clone()),
            parent: facts.parent_session_id.clone(),
        },
        TranscriptFileRole::CodexSessionIndex => TranscriptSessionLink::default(),
    }
}

/// What a pass may still spend.
struct PassBudget {
    deadline: Instant,
    bytes_left: u64,
}

impl PassBudget {
    fn spent(&self) -> bool {
        self.bytes_left == 0 || Instant::now() >= self.deadline
    }

    fn spend(&mut self, bytes: u64) {
        self.bytes_left = self.bytes_left.saturating_sub(bytes);
    }
}

/// Why reading a file stopped.
enum FileReadEnd {
    /// At the listed size, or before a trailing line still being written.
    CaughtUp,
    /// The pass's time or byte budget ran out first.
    OutOfBudget,
    /// Reading failed; the cursor stays where the last chunk left it.
    Failed(anyhow::Error),
}

/// How far a file was read, and why reading stopped.
struct FileRead {
    offset: u64,
    unreadable: u64,
    end: FileReadEnd,
}

/// The indexed files a home's complete listing no longer holds: deleted, or moved elsewhere.
fn files_gone<'a>(
    cursors: &'a HashMap<TranscriptFilePath, TranscriptFileCursor>,
    homes_listed: &[PathBuf],
    listed: &[TranscriptFileEntry],
) -> Vec<&'a TranscriptFilePath> {
    let listed: HashSet<&TranscriptFilePath> = listed.iter().map(|entry| &entry.path).collect();
    let mut gone: Vec<_> = cursors
        .keys()
        .filter(|path| !listed.contains(path))
        .filter(|path| {
            homes_listed
                .iter()
                .any(|home| path.as_path().starts_with(home))
        })
        .collect();
    gone.sort();
    gone
}

/// Reads what each home's transcripts added since the last pass, most recent first, until the
/// deadline or byte budget; a later pass continues where it stopped. A file that shrank or
/// changed identity is read again from the start, one a complete listing no longer holds is
/// forgotten, and one whose home's account was renamed moves to the new name without being read
/// again. Unreadable lines are counted and skipped, and a home or file that fails to read is
/// reported and left for a later pass.
#[cqrsy::command]
pub async fn execute(
    command: CatchUpAgentTranscripts<'_>,
    files: &impl TranscriptFiles,
    store: &impl TranscriptIndexStore,
) -> anyhow::Result<CaughtUpAgentTranscripts> {
    let mut caught_up = CaughtUpAgentTranscripts::default();
    let discovered = match files.discover_homes(&command.homes.home_directory).await {
        Ok(discovered) => discovered,
        Err(error) => {
            caught_up.fail(command.homes.home_directory.clone(), error);
            Vec::new()
        }
    };
    let mut entries = Vec::new();
    let mut homes_listed = Vec::new();
    for home in resolve_transcript_homes(command.homes, discovered) {
        match files.list_files(&home).await {
            Ok(listing) => {
                if listing.complete {
                    homes_listed.push(home.path);
                }
                entries.extend(listing.files);
            }
            Err(error) => caught_up.fail(home.path, error),
        }
    }
    let cursors = store.cursors().await?;
    for path in files_gone(&cursors, &homes_listed, &entries) {
        store.forget_file(path).await?;
        caught_up.files_removed += 1;
    }
    for entry in &entries {
        if cursors
            .get(&entry.path)
            .is_some_and(|cursor| cursor.account != entry.account)
        {
            store
                .move_file_to_account(&entry.path, &entry.account)
                .await?;
            caught_up.files_moved += 1;
        }
    }
    let mut budget = PassBudget {
        deadline: command.deadline,
        bytes_left: command.bytes_max,
    };
    for (entry, start) in plan_files(entries, &cursors) {
        if budget.spent() {
            caught_up.leave_pending(entry.size.saturating_sub(start.offset()));
            continue;
        }
        if start == TranscriptFileStart::Reindex {
            store.forget_file(&entry.path).await?;
        }
        let offset = start.offset();
        let read = match entry.role {
            TranscriptFileRole::CodexSessionIndex => {
                read_session_index(&entry, offset, &mut budget, files, store).await?
            }
            _ => read_transcript(&entry, offset, &mut budget, files, store).await?,
        };
        caught_up.bytes_read += read.offset.saturating_sub(offset);
        caught_up.unreadable_lines += read.unreadable;
        match read.end {
            FileReadEnd::CaughtUp => {}
            FileReadEnd::OutOfBudget => {
                caught_up.leave_pending(entry.size.saturating_sub(read.offset));
            }
            FileReadEnd::Failed(error) => caught_up.fail(entry.path.as_path().to_owned(), error),
        }
    }
    if caught_up.bytes_read > 0 || caught_up.files_removed > 0 || caught_up.files_moved > 0 {
        store.optimize().await?;
    }
    Ok(caught_up)
}

/// Feeds the file's complete lines after `offset` to its digest, one chunk at a time, storing
/// each chunk's turns and the digest's state with the cursor after it.
async fn read_transcript(
    entry: &TranscriptFileEntry,
    mut offset: u64,
    budget: &mut PassBudget,
    files: &impl TranscriptFiles,
    store: &impl TranscriptIndexStore,
) -> anyhow::Result<FileRead> {
    let harness = entry.role.harness();
    let state = match offset {
        0 => None,
        _ => store.digest_state(&entry.path).await?,
    };
    // A cursor without its digest means the digest was lost, so the file is read again.
    if state.is_none() && offset > 0 {
        store.forget_file(&entry.path).await?;
        offset = 0;
    }
    let mut digest = TranscriptDigest::resume(state.unwrap_or_else(|| {
        TranscriptDigestState::new(TranscriptTokenAccounting::for_harness(harness))
    }));
    let meta = match (&entry.role, offset) {
        (
            TranscriptFileRole::ClaudeSubagent {
                meta: Some(meta), ..
            },
            0,
        ) => files.read_subagent_meta(meta).await.ok().flatten(),
        _ => None,
    };
    let mut unreadable = 0;
    // Each chunk moves the cursor forward, and the loop ends at the listed size, a chunk that
    // reads nothing, or the budget.
    let end = loop {
        if offset >= entry.size {
            break FileReadEnd::CaughtUp;
        }
        if budget.spent() {
            break FileReadEnd::OutOfBudget;
        }
        let read = match files.read_lines(&entry.path, harness, offset).await {
            Ok(read) => read,
            Err(failure) => break FileReadEnd::Failed(failure),
        };
        if read.end_offset <= offset {
            break FileReadEnd::CaughtUp;
        }
        for line in read.lines {
            digest.apply_line(line);
        }
        let link = session_link(&entry.role, digest.facts());
        let mut completed_turns = digest.take_completed_turns();
        // Subagents' prompts and answers are not searched, so only their totals are kept.
        if link.parent.is_some() {
            completed_turns.clear();
        }
        store
            .save_transcript_pass(TranscriptPass {
                file: entry,
                offset: read.end_offset,
                link: &link,
                subagent_meta: meta.as_ref().filter(|_| offset == 0),
                state: digest.state(),
                completed_turns: &completed_turns,
                unreadable: read.unreadable,
            })
            .await?;
        budget.spend(read.end_offset - offset);
        unreadable += read.unreadable;
        offset = read.end_offset;
    };
    Ok(FileRead {
        offset,
        unreadable,
        end,
    })
}

async fn read_session_index(
    entry: &TranscriptFileEntry,
    mut offset: u64,
    budget: &mut PassBudget,
    files: &impl TranscriptFiles,
    store: &impl TranscriptIndexStore,
) -> anyhow::Result<FileRead> {
    let mut unreadable = 0;
    // Each chunk moves the cursor forward, and the loop ends at the listed size, a chunk that
    // reads nothing, or the budget.
    let end = loop {
        if offset >= entry.size {
            break FileReadEnd::CaughtUp;
        }
        if budget.spent() {
            break FileReadEnd::OutOfBudget;
        }
        let read = match files.read_session_index(&entry.path, offset).await {
            Ok(read) => read,
            Err(failure) => break FileReadEnd::Failed(failure),
        };
        if read.end_offset <= offset {
            break FileReadEnd::CaughtUp;
        }
        store
            .save_session_index_pass(TranscriptSessionIndexPass {
                file: entry,
                offset: read.end_offset,
                entries: &read.entries,
                unreadable: read.unreadable,
            })
            .await?;
        budget.spend(read.end_offset - offset);
        unreadable += read.unreadable;
        offset = read.end_offset;
    };
    Ok(FileRead {
        offset,
        unreadable,
        end,
    })
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use mimux_models::{
        agents::{
            AgentHarness,
            transcripts::{TranscriptAccount, TranscriptSessionId},
        },
        claude_usage::ClaudeAccountName,
    };

    use super::*;
    use crate::agents::transcript_files::TranscriptFileIdentity;

    fn session(id: &str) -> TranscriptSessionId {
        TranscriptSessionId::try_new(id.to_owned()).unwrap()
    }

    fn entry(path: &str, role: TranscriptFileRole, size: u64, inode: u64) -> TranscriptFileEntry {
        TranscriptFileEntry {
            path: TranscriptFilePath::try_new(PathBuf::from(path)).unwrap(),
            account: TranscriptAccount {
                harness: role.harness(),
                name: ClaudeAccountName::try_new("main".to_owned()).unwrap(),
            },
            role,
            size,
            identity: TranscriptFileIdentity { inode },
            modified_at_ns: i64::try_from(inode).unwrap(),
        }
    }

    fn rollout(path: &str, size: u64, inode: u64) -> TranscriptFileEntry {
        entry(
            path,
            TranscriptFileRole::CodexRollout { session: None },
            size,
            inode,
        )
    }

    fn account(name: &str) -> TranscriptAccount {
        TranscriptAccount {
            harness: AgentHarness::Codex,
            name: ClaudeAccountName::try_new(name.to_owned()).unwrap(),
        }
    }

    fn cursor(offset: u64, inode: u64) -> TranscriptFileCursor {
        TranscriptFileCursor {
            identity: TranscriptFileIdentity { inode },
            offset,
            account: account("main"),
        }
    }

    #[test]
    fn files_resume_after_their_cursor_and_restart_when_they_shrink_or_are_replaced() {
        let file = rollout("/h/a.jsonl", 100, 7);
        assert_eq!(plan_file(&file, None), Some(TranscriptFileStart::Resume(0)));
        assert_eq!(plan_file(&rollout("/h/a.jsonl", 0, 7), None), None);
        assert_eq!(plan_file(&file, Some(&cursor(100, 7))), None);
        assert_eq!(
            plan_file(&file, Some(&cursor(40, 7))),
            Some(TranscriptFileStart::Resume(40))
        );
        assert_eq!(
            plan_file(&file, Some(&cursor(140, 7))),
            Some(TranscriptFileStart::Reindex)
        );
        assert_eq!(
            plan_file(&file, Some(&cursor(100, 8))),
            Some(TranscriptFileStart::Reindex)
        );
    }

    #[test]
    fn files_gone_are_those_a_complete_listing_of_their_home_left_out() {
        let path = |path: &str| TranscriptFilePath::try_new(PathBuf::from(path)).unwrap();
        let cursors = HashMap::from([
            (path("/h/.codex/sessions/kept.jsonl"), cursor(5, 1)),
            (path("/h/.codex/sessions/gone.jsonl"), cursor(5, 2)),
            (path("/h/.codex-alt/sessions/unlisted.jsonl"), cursor(5, 3)),
        ]);
        let gone = files_gone(
            &cursors,
            &[PathBuf::from("/h/.codex")],
            &[rollout("/h/.codex/sessions/kept.jsonl", 5, 1)],
        );
        assert_eq!(gone, [&path("/h/.codex/sessions/gone.jsonl")]);
    }

    #[test]
    fn session_indexes_come_first_then_the_most_recently_modified() {
        let index = entry(
            "/h/session_index.jsonl",
            TranscriptFileRole::CodexSessionIndex,
            10,
            1,
        );
        let cursors = HashMap::from([(
            TranscriptFilePath::try_new(PathBuf::from("/h/done.jsonl")).unwrap(),
            cursor(5, 9),
        )]);
        let plans = plan_files(
            vec![
                rollout("/h/old.jsonl", 10, 2),
                rollout("/h/done.jsonl", 5, 9),
                index,
                rollout("/h/new.jsonl", 10, 5),
            ],
            &cursors,
        );
        let order: Vec<_> = plans
            .iter()
            .map(|(entry, _)| entry.path.as_str().to_owned())
            .collect();
        assert_eq!(
            order,
            ["/h/session_index.jsonl", "/h/new.jsonl", "/h/old.jsonl"]
        );
    }

    #[test]
    fn subagents_take_their_ids_from_paths_and_rollouts_from_their_records() {
        let facts = TranscriptFacts {
            session_id: Some(session("parent")),
            ..TranscriptFacts::default()
        };
        let subagent = TranscriptFileRole::ClaudeSubagent {
            parent: session("parent"),
            agent: session("agent-1"),
            meta: None,
        };
        assert_eq!(
            session_link(&subagent, &facts),
            TranscriptSessionLink {
                session: Some(session("agent-1")),
                parent: Some(session("parent")),
            }
        );
        let named = TranscriptFileRole::CodexRollout {
            session: Some(session("from-name")),
        };
        assert_eq!(
            session_link(&named, &TranscriptFacts::default()).session,
            Some(session("from-name"))
        );
        let child = TranscriptFacts {
            session_id: Some(session("child")),
            parent_session_id: Some(session("parent")),
            ..TranscriptFacts::default()
        };
        assert_eq!(
            session_link(&named, &child),
            TranscriptSessionLink {
                session: Some(session("child")),
                parent: Some(session("parent")),
            }
        );
        assert_eq!(AgentHarness::Codex, named.harness());
    }
}
