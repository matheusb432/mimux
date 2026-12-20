use std::{
    collections::BTreeSet,
    path::Path,
    time::{Duration, SystemTime},
};

use anyhow::Context as _;
use filetime::FileTime;
use gix::{
    index::entry::{Flags, Mode, Stat, stat::Time},
    status::{
        index_worktree,
        plumbing::index_as_worktree::{Change, EntryStatus},
    },
    worktree::IndexPersistedOrInMemory,
};

/// How far a refreshed index's timestamp trails its read's start, so files written meanwhile stay
/// racy even though the kernel stamps them with a coarse clock that can lag the system clock.
const RACY_MARGIN: Duration = Duration::from_secs(1);

/// Makes status compare an entry on its next read, unlike Git's zero size, which would also lose
/// the shortcut that reports a file of another size as changed without running its clean filter.
const MTIME_MATCHING_NO_FILE: Time = Time {
    secs: u32::MAX,
    nsecs: 0,
};

/// Worktree stat information that status reads refresh in memory, because they never write Git's
/// index.
///
/// Without it, every read re-runs clean filters such as Git LFS on each file whose stat changed
/// while its content did not.
#[derive(Default)]
pub(super) struct StatusIndexRefresh(Option<RefreshedIndex>);

struct RefreshedIndex {
    source_checksum: gix::hash::ObjectId,
    index: IndexPersistedOrInMemory,
    unsettled_stats: Vec<UnsettledStat>,
}

/// A recorded stat whose change time shares a whole second with a possible later write.
///
/// Status compares stats by the second, and a modification time older than the index timestamp
/// says the entry is not racy, so a same-size write that restores the modification time within
/// that second would otherwise go unseen.
struct UnsettledStat {
    entry_index: usize,
    stat: Stat,
}

/// Clock readings taken before a status read compares any file.
#[derive(Clone, Copy)]
struct ReadStart {
    /// An inode changed at or after this instant may have changed after its comparison.
    changes_from: Time,
    /// A file modified at or after this instant may have changed after its comparison, given the
    /// lag of the clock that stamps files.
    racy_from: Time,
    index_timestamp: FileTime,
}

impl ReadStart {
    fn now() -> Self {
        // Linux can stamp a later inode change with the current coarse tick, which
        // predates a fine clock reading even when the write happened during status.
        #[cfg(target_os = "linux")]
        let now = {
            use rustix::time::{ClockId, clock_gettime};

            SystemTime::UNIX_EPOCH
                + Duration::try_from(clock_gettime(ClockId::RealtimeCoarse)).unwrap_or_default()
        };
        #[cfg(not(target_os = "linux"))]
        let now = SystemTime::now();
        let racy_from = now
            .checked_sub(RACY_MARGIN)
            .unwrap_or(SystemTime::UNIX_EPOCH);
        Self {
            changes_from: Time::try_from(now).unwrap_or_default(),
            racy_from: Time::try_from(racy_from).unwrap_or_default(),
            index_timestamp: FileTime::from_system_time(racy_from),
        }
    }

    /// Whether `stat` predates the read, so it describes the file the read looked at.
    fn vouches_for(&self, stat: &Stat) -> bool {
        stat.mtime < self.racy_from && stat.ctime < self.changes_from
    }

    /// Whether every later write to the file will change this stat's whole second of change time.
    fn is_settled(&self, stat: &Stat) -> bool {
        stat.ctime.secs < self.racy_from.secs
    }
}

/// Entries a completed read found changed, whose stat information it therefore did not refresh.
#[derive(Default)]
struct ReportedEntries {
    indices: BTreeSet<usize>,
    racily_clean_indices: BTreeSet<usize>,
}

impl ReportedEntries {
    fn add(&mut self, item: &gix::status::Item) {
        self.indices.extend(reported_entry_index(item));
        self.racily_clean_indices
            .extend(racily_clean_entry_index(item));
    }
}

impl StatusIndexRefresh {
    /// Runs `status` against the refreshed index while Git's index is unchanged and passes each
    /// item to `visit`.
    pub(super) fn read(
        &mut self,
        repository: &gix::Repository,
        status: gix::status::Platform<'_, gix::progress::Discard>,
        mut visit: impl FnMut(gix::status::Item) -> anyhow::Result<()>,
    ) -> anyhow::Result<()> {
        let read_start = ReadStart::now();
        let persisted = repository.index_or_empty()?;
        let source_checksum = persisted.checksum();
        let (index, unsettled_stats) = self
            .take_index(repository, source_checksum, read_start)
            .map_or_else(
                || (IndexPersistedOrInMemory::Persisted(persisted), Vec::new()),
                |refreshed| (refreshed.index, refreshed.unsettled_stats),
            );
        let mut items = status
            .index(index)
            .into_iter(Vec::<gix::bstr::BString>::new())
            .context("start Git status")?;
        let mut reported = ReportedEntries::default();
        for item in items.by_ref() {
            let item = item.context("read Git status entry")?;
            reported.add(&item);
            visit(item)?;
        }
        self.0 =
            source_checksum
                .zip(items.into_outcome())
                .and_then(|(source_checksum, outcome)| {
                    if outcome.has_changes() {
                        let (index, unsettled_stats) = record_stats(
                            outcome.worktree_index,
                            repository.workdir()?,
                            &reported,
                            read_start,
                        );
                        return Some(RefreshedIndex {
                            source_checksum,
                            index: IndexPersistedOrInMemory::InMemory(index),
                            unsettled_stats,
                        });
                    }
                    match outcome.worktree_index {
                        IndexPersistedOrInMemory::Persisted(_) => None,
                        index @ IndexPersistedOrInMemory::InMemory(_) => Some(RefreshedIndex {
                            source_checksum,
                            index,
                            unsettled_stats,
                        }),
                    }
                });
        Ok(())
    }

    /// Bytes the refreshed index holds beyond the repository's own index.
    pub(super) fn retained_bytes(&self) -> usize {
        match self.0.as_ref().map(|refreshed| &refreshed.index) {
            Some(IndexPersistedOrInMemory::InMemory(index)) => {
                std::mem::size_of_val(index.entries()) + index.path_backing().len()
            }
            Some(IndexPersistedOrInMemory::Persisted(_)) | None => 0,
        }
    }

    fn take_index(
        &mut self,
        repository: &gix::Repository,
        source_checksum: Option<gix::hash::ObjectId>,
        read_start: ReadStart,
    ) -> Option<RefreshedIndex> {
        let mut refreshed = self.0.take()?;
        if Some(refreshed.source_checksum) != source_checksum {
            return None;
        }
        refreshed.check_unsettled_stats(repository.workdir()?, read_start);
        Some(refreshed)
    }
}

impl RefreshedIndex {
    /// Makes the coming read compare each file written since its stat was recorded, and stops
    /// checking stats whose second has passed, because any later write changes that second.
    fn check_unsettled_stats(&mut self, workdir: &Path, read_start: ReadStart) {
        let IndexPersistedOrInMemory::InMemory(index) = &mut self.index else {
            return;
        };
        let (entries, path_backing) = index.entries_mut_and_pathbacking();
        self.unsettled_stats.retain(|unsettled| {
            let entry = &mut entries[unsettled.entry_index];
            if worktree_stat(entry, path_backing, workdir) != Some(unsettled.stat) {
                entry.stat.mtime = MTIME_MATCHING_NO_FILE;
                return false;
            }
            !read_start.is_settled(&unsettled.stat)
        });
    }
}

/// Records what a completed read learned without writing Git's index.
///
/// gix keeps the stat of each comparison to itself, so this reads them again and records only a
/// stat `read_start` vouches for. A file written since keeps its old stat for the next read to
/// compare. Recording it instead would claim a comparison that never happened, and its size would
/// make status report the file as changed without comparing it once the write is undone.
fn record_stats(
    index: IndexPersistedOrInMemory,
    workdir: &Path,
    reported: &ReportedEntries,
    read_start: ReadStart,
) -> (gix::index::File, Vec<UnsettledStat>) {
    let mut index = match index {
        IndexPersistedOrInMemory::Persisted(persisted) => (**persisted).clone(),
        IndexPersistedOrInMemory::InMemory(index) => index,
    };
    let mut unsettled_stats = Vec::new();
    let (entries, path_backing) = index.entries_mut_and_pathbacking();
    for (entry_index, entry) in entries.iter_mut().enumerate() {
        if reported.racily_clean_indices.contains(&entry_index) {
            // The new timestamp would otherwise make this entry's matching stat look clean.
            entry.stat.mtime = MTIME_MATCHING_NO_FILE;
        }
        if reported.indices.contains(&entry_index) || !is_compared_file(entry) {
            continue;
        }
        let Some(stat) =
            worktree_stat(entry, path_backing, workdir).filter(|stat| read_start.vouches_for(stat))
        else {
            continue;
        };
        entry.stat = stat;
        if !read_start.is_settled(&stat) {
            unsettled_stats.push(UnsettledStat { entry_index, stat });
        }
    }
    index.set_timestamp(read_start.index_timestamp);
    (index, unsettled_stats)
}

/// Whether status compares this entry with a regular worktree file instead of skipping it or
/// reporting it without a comparison.
fn is_compared_file(entry: &gix::index::Entry) -> bool {
    (entry.mode == Mode::FILE || entry.mode == Mode::FILE_EXECUTABLE)
        && entry.stage_raw() == 0
        && !entry.flags.intersects(
            Flags::UPTODATE
                | Flags::SKIP_WORKTREE
                | Flags::ASSUME_VALID
                | Flags::FSMONITOR_VALID
                | Flags::INTENT_TO_ADD,
        )
}

/// The stat of the regular file at `entry`'s path, or `None` when it has no native path form or
/// is no longer a regular file, so the entry keeps its stale stat and is compared again.
fn worktree_stat(
    entry: &gix::index::Entry,
    path_backing: &gix::index::PathStorageRef,
    workdir: &Path,
) -> Option<Stat> {
    let relative_path = gix::path::from_bstr(entry.path_in(path_backing)).ok()?;
    let metadata =
        gix::index::fs::Metadata::from_path_no_follow(&workdir.join(relative_path)).ok()?;
    if !metadata.is_file() {
        return None;
    }
    Stat::from_fs(&metadata).ok()
}

fn reported_entry_index(item: &gix::status::Item) -> Option<usize> {
    match item {
        gix::status::Item::IndexWorktree(index_worktree::Item::Modification {
            entry_index,
            ..
        }) => Some(*entry_index),
        gix::status::Item::IndexWorktree(index_worktree::Item::Rewrite {
            source:
                index_worktree::RewriteSource::RewriteFromIndex {
                    source_entry_index, ..
                },
            ..
        }) => Some(*source_entry_index),
        gix::status::Item::IndexWorktree(_) | gix::status::Item::TreeIndex(_) => None,
    }
}

fn racily_clean_entry_index(item: &gix::status::Item) -> Option<usize> {
    match item {
        gix::status::Item::IndexWorktree(index_worktree::Item::Modification {
            entry_index,
            status:
                EntryStatus::Change(Change::Modification {
                    set_entry_stat_size_zero: true,
                    ..
                }),
            ..
        }) => Some(*entry_index),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, SystemTime};

    use filetime::FileTime;
    use gtl_application::ports::{GitClient as _, GitEffect};
    use gtl_models::paths::RepositoryRoot;

    use super::{
        super::{HybridGitClient, status_context::StatusContextScope},
        StatusIndexRefresh,
    };
    use crate::testing::TestRepository;

    /// Long enough that a file written now has an older whole second than a later read's
    /// timestamp, which is when Git and gix stop treating its modification time as racy.
    const RACY_WINDOW_PASSED: Duration = Duration::from_millis(2_100);

    fn changed_files(root: &RepositoryRoot) -> anyhow::Result<Vec<String>> {
        match HybridGitClient.working_tree(root)? {
            GitEffect::Applied(working_tree) => Ok(working_tree
                .files
                .into_iter()
                .map(|file| format!("{} {}", file.status, file.path.display()))
                .collect()),
            GitEffect::Rejected(detail) => anyhow::bail!(detail),
        }
    }

    fn not_racy_mtime() -> FileTime {
        FileTime::from_system_time(SystemTime::now() - Duration::from_secs(10))
    }

    // Filter reuse requires the inode change to predate the first comparison.
    fn prepare_stale_stat(path: &std::path::Path) -> anyhow::Result<()> {
        filetime::set_file_mtime(path, not_racy_mtime())?;
        let changed = SystemTime::now();
        let deadline = std::time::Instant::now() + Duration::from_secs(1);
        while SystemTime::from(super::ReadStart::now().changes_from) <= changed {
            anyhow::ensure!(std::time::Instant::now() < deadline, "status clock stalled");
            std::thread::sleep(Duration::from_millis(1));
        }
        Ok(())
    }

    fn committed_file(contents: &str) -> TestRepository {
        let repository = TestRepository::new();
        repository.write("file", contents);
        repository.commit_all("initial");
        repository
    }

    #[test]
    fn retained_status_follows_every_round_of_edits_and_undos() -> anyhow::Result<()> {
        for (kind, edit) in [("size-changing", "edited\n"), ("same-size", "VALUE\n")] {
            let repository = committed_file("value\n");
            let root = repository.root();
            let index_path = repository.path().join(".git/index");
            let index_before = std::fs::read(&index_path)?;
            let _scope = StatusContextScope::retained();

            for round in 1..=3 {
                repository.write("file", edit);
                assert_eq!(changed_files(&root)?, ["M file"], "{kind} edit {round}");
                repository.write("file", "value\n");
                assert_eq!(
                    changed_files(&root)?,
                    Vec::<String>::new(),
                    "{kind} undo {round}"
                );
            }

            assert_eq!(std::fs::read(&index_path)?, index_before);
        }
        Ok(())
    }

    #[test]
    fn retained_status_keeps_reporting_an_edit_after_its_mtime_stops_being_racy()
    -> anyhow::Result<()> {
        let repository = TestRepository::new();
        repository.write("resized", "value\n");
        repository.write("rewritten", "value\n");
        repository.commit_all("initial");
        let root = repository.root();
        let _scope = StatusContextScope::retained();
        let edited = ["M resized", "M rewritten"];
        for file in ["resized", "rewritten"] {
            repository.write(file, "edits\n");
        }
        assert_eq!(changed_files(&root)?, edited);
        for file in ["resized", "rewritten"] {
            repository.write(file, "value\n");
        }
        assert_eq!(changed_files(&root)?, Vec::<String>::new());

        repository.write("resized", "resized\n");
        repository.write("rewritten", "edited\n");
        for read in 0..3 {
            assert_eq!(changed_files(&root)?, edited, "read {read}");
            std::thread::sleep(RACY_WINDOW_PASSED);
        }
        assert_eq!(changed_files(&root)?, edited);
        assert_eq!(changed_files(&root)?, edited);
        Ok(())
    }

    #[test]
    fn retained_status_reports_a_same_size_edit_that_restores_the_mtime() -> anyhow::Result<()> {
        for pause_before_edit in [Duration::ZERO, RACY_WINDOW_PASSED] {
            let repository = committed_file("value\n");
            let root = repository.root();
            let path = repository.path().join("file");
            let mtime = not_racy_mtime();
            filetime::set_file_mtime(&path, mtime)?;
            let _scope = StatusContextScope::retained();
            assert_eq!(changed_files(&root)?, Vec::<String>::new());
            std::thread::sleep(pause_before_edit);
            assert_eq!(changed_files(&root)?, Vec::<String>::new());

            for round in 1..=2 {
                repository.write("file", "VALUE\n");
                filetime::set_file_mtime(&path, mtime)?;
                assert_eq!(changed_files(&root)?, ["M file"], "round {round}");
                assert_eq!(changed_files(&root)?, ["M file"], "round {round} reread");
                repository.write("file", "value\n");
                filetime::set_file_mtime(&path, mtime)?;
                assert_eq!(
                    changed_files(&root)?,
                    Vec::<String>::new(),
                    "round {round} undo"
                );
            }
        }
        Ok(())
    }

    #[test]
    fn retained_status_keeps_reporting_a_racily_clean_edit() -> anyhow::Result<()> {
        let repository = TestRepository::new();
        // Starts just past a second so the commit and the edit share it, allowing for the coarse
        // clock that stamps files.
        let since_second = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH)?;
        std::thread::sleep(Duration::from_nanos(
            1_020_000_000 - u64::from(since_second.subsec_nanos()),
        ));
        repository.write("file", "value\n");
        repository.commit_all("initial");
        repository.write("file", "VALUE\n");
        let root = repository.root();
        let _scope = StatusContextScope::retained();

        for read in 0..3 {
            assert_eq!(changed_files(&root)?, ["M file"], "read {read}");
            std::thread::sleep(RACY_WINDOW_PASSED);
        }
        assert_eq!(changed_files(&root)?, ["M file"]);
        repository.write("file", "value\n");
        assert_eq!(changed_files(&root)?, Vec::<String>::new());
        Ok(())
    }

    fn read_reported_paths(
        repository: &gix::Repository,
        refresh: &mut StatusIndexRefresh,
        mut during_read: impl FnMut(),
    ) -> anyhow::Result<Vec<String>> {
        let status = repository
            .status(gix::progress::Discard)?
            .index_worktree_options_mut(|options| options.thread_limit = Some(1));
        let mut reported = Vec::new();
        refresh.read(repository, status, |item| {
            reported.push(item.location().to_string());
            during_read();
            Ok(())
        })?;
        Ok(reported)
    }

    #[test]
    fn retained_status_compares_a_file_written_during_the_read_again() -> anyhow::Result<()> {
        let mtime = not_racy_mtime();
        for (kind, edit, mtime_after_edit) in [
            ("same-size with restored mtime", "VALUE\n", mtime),
            ("size-changing", "edited\n", FileTime::now()),
        ] {
            let repository = TestRepository::new();
            repository.write("dirty", "value\n");
            repository.write("written", "value\n");
            repository.commit_all("initial");
            repository.write("dirty", "edited\n");
            let written = repository.path().join("written");
            filetime::set_file_mtime(&written, mtime)?;
            let gix_repository = gix::open(repository.path())?;
            let mut refresh = StatusIndexRefresh::default();

            let first = read_reported_paths(&gix_repository, &mut refresh, || {
                repository.write("written", edit);
                filetime::set_file_mtime(&written, mtime_after_edit).unwrap();
            })?;
            assert_eq!(first, ["dirty"], "{kind}");

            assert_eq!(
                read_reported_paths(&gix_repository, &mut refresh, || ())?,
                ["dirty", "written"],
                "{kind}"
            );
            repository.write("written", "value\n");
            assert_eq!(
                read_reported_paths(&gix_repository, &mut refresh, || ())?,
                ["dirty"],
                "{kind} undo"
            );
        }
        Ok(())
    }

    #[test]
    fn retained_status_cleans_a_file_with_stale_stat_once() -> anyhow::Result<()> {
        let repository = TestRepository::new();
        let cleans_path = repository.path().join(".git/cleans");
        repository.git(&[
            "config",
            "filter.counted.clean",
            &format!("sh -c 'echo >> {}; cat'", cleans_path.display()),
        ]);
        repository.write(".gitattributes", "*.bin filter=counted\n");
        repository.write("asset.bin", "content");
        repository.commit_all("initial");
        repository.write("asset.bin", "content");
        prepare_stale_stat(&repository.path().join("asset.bin"))?;
        let cleans = || {
            std::fs::read_to_string(&cleans_path)
                .unwrap_or_default()
                .lines()
                .count()
        };
        let root = repository.root();
        let _scope = StatusContextScope::retained();
        let cleans_before = cleans();

        for _ in 0..3 {
            assert_eq!(changed_files(&root)?, Vec::<String>::new());
        }
        assert_eq!(cleans(), cleans_before + 1);

        repository.write("asset.bin", "changed");
        assert_eq!(changed_files(&root)?, ["M asset.bin"]);
        repository.git(&["add", "asset.bin"]);
        assert_eq!(changed_files(&root)?, ["M asset.bin"]);
        repository.commit_all("changed");
        assert_eq!(changed_files(&root)?, Vec::<String>::new());
        Ok(())
    }

    #[test]
    fn retained_status_cleans_an_undone_file_once_per_stat_change() -> anyhow::Result<()> {
        let repository = TestRepository::new();
        let cleans_path = repository.path().join(".git/cleans");
        repository.git(&[
            "config",
            "filter.counted.clean",
            &format!("sh -c 'echo >> {}; cat'", cleans_path.display()),
        ]);
        repository.write(".gitattributes", "*.bin filter=counted\n");
        repository.write("asset.bin", "content");
        repository.commit_all("initial");
        let asset = repository.path().join("asset.bin");
        prepare_stale_stat(&asset)?;
        let cleans = || {
            std::fs::read_to_string(&cleans_path)
                .unwrap_or_default()
                .lines()
                .count()
        };
        let root = repository.root();
        let _scope = StatusContextScope::retained();
        assert_eq!(changed_files(&root)?, Vec::<String>::new());

        for round in 1..=3 {
            let cleans_before = cleans();
            repository.write("asset.bin", "resized content");
            filetime::set_file_mtime(&asset, not_racy_mtime())?;
            for _ in 0..2 {
                assert_eq!(changed_files(&root)?, ["M asset.bin"], "round {round}");
            }
            assert_eq!(cleans(), cleans_before, "size change, round {round}");

            repository.write("asset.bin", "content");
            prepare_stale_stat(&asset)?;
            for _ in 0..3 {
                assert_eq!(
                    changed_files(&root)?,
                    Vec::<String>::new(),
                    "undo, round {round}"
                );
            }
            assert_eq!(cleans(), cleans_before + 1, "undo, round {round}");
        }
        Ok(())
    }

    /// Long-running daemons accumulate a zombie for every filter process a status read leaves
    /// unwaited.
    #[cfg(target_os = "linux")]
    #[test]
    fn status_reaps_its_long_running_filter_processes() -> anyhow::Result<()> {
        let repository = TestRepository::new();
        repository.write(".gitattributes", "*.bin filter=served\n");
        repository.write("asset.bin", "content");
        repository.commit_all("initial");
        // Answers the handshake and one clean request with the committed content in Git's
        // pkt-line framing, then exits once the client closes its input.
        let driver_path = repository.path().join(".git/filter-driver.sh");
        std::fs::write(
            &driver_path,
            "printf '0016git-filter-server\\n000eversion=2\\n0000'\n\
             printf '0015capability=clean\\n0000'\n\
             printf '0013status=success\\n0000000bcontent00000000'\n\
             cat > /dev/null\n",
        )?;
        repository.git(&[
            "config",
            "filter.served.process",
            &format!("sh {}", driver_path.display()),
        ]);
        filetime::set_file_mtime(repository.path().join("asset.bin"), not_racy_mtime())?;

        let GitEffect::Applied(snapshot) = HybridGitClient.status_snapshot(&repository.root())?
        else {
            anyhow::bail!("status was rejected");
        };

        assert_eq!(snapshot.working_tree.files, Vec::new());
        assert_eq!(child_process_ids(), Vec::<u32>::new());
        Ok(())
    }

    #[cfg(target_os = "linux")]
    fn child_process_ids() -> Vec<u32> {
        let parent = std::process::id();
        std::fs::read_dir("/proc")
            .unwrap()
            .filter_map(|entry| {
                let id: u32 = entry.ok()?.file_name().to_str()?.parse().ok()?;
                let stat = std::fs::read_to_string(format!("/proc/{id}/stat")).ok()?;
                // The parent ID follows the state after the parenthesized command name.
                let parent_id: u32 = stat
                    .rsplit_once(')')?
                    .1
                    .split_whitespace()
                    .nth(1)?
                    .parse()
                    .ok()?;
                (parent_id == parent).then_some(id)
            })
            .collect()
    }
}
