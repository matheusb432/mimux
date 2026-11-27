#[cfg(not(target_os = "linux"))]
use std::time::SystemTime;
use std::{
    collections::{HashMap, VecDeque},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use pwf_application::ports::task_search::{TaskSearchReader, TaskSearchRecord};
use pwf_models::project::Project;

use super::{ObsidianStore, ObsidianStoreError, task_record::task_summary_metadata};
use crate::obsidian::{
    MarkdownFile, MarkdownFileError, identity::parse_task_metadata, project_snapshot_backup_path,
    project_snapshot_path, sync_artifact::is_sync_artifact, task_folder::TaskFolder,
};

const SEARCH_BYTES_MAX: usize = 64 * 1024 * 1024;
const SEARCH_DIRECTORIES_MAX: usize = 256;
/// Passes over a task directory before a search keeps what the last pass read.
const SEARCH_PASSES_MAX: usize = 2;

pub(super) struct SearchCache {
    entries: Mutex<VecDeque<Directory>>,
    bytes_max: usize,
}

impl Default for SearchCache {
    fn default() -> Self {
        Self {
            entries: Mutex::default(),
            bytes_max: SEARCH_BYTES_MAX,
        }
    }
}

struct Directory {
    path: PathBuf,
    files: HashMap<PathBuf, CachedFile>,
    bytes: usize,
    stamp: Option<FileStamp>,
    records: Vec<Arc<TaskSearchRecord>>,
}

struct CachedFile {
    stamp: FileStamp,
    record: Option<Arc<TaskSearchRecord>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct FileStamp {
    length: u64,
    #[cfg(target_os = "linux")]
    modified: (i64, i64),
    #[cfg(not(target_os = "linux"))]
    modified: Option<SystemTime>,
    #[cfg(not(target_os = "linux"))]
    created: Option<SystemTime>,
    #[cfg(unix)]
    identity: (u64, u64, i64, i64),
}

impl From<fs::Metadata> for FileStamp {
    fn from(metadata: fs::Metadata) -> Self {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt as _;
        Self {
            length: metadata.len(),
            #[cfg(target_os = "linux")]
            modified: (metadata.mtime(), metadata.mtime_nsec()),
            #[cfg(not(target_os = "linux"))]
            modified: metadata.modified().ok(),
            #[cfg(not(target_os = "linux"))]
            created: metadata.created().ok(),
            #[cfg(unix)]
            identity: {
                (
                    metadata.dev(),
                    metadata.ino(),
                    metadata.ctime(),
                    metadata.ctime_nsec(),
                )
            },
        }
    }
}

struct MetadataReader {
    #[cfg(target_os = "linux")]
    directory: Option<fs::File>,
}

impl MetadataReader {
    fn new(path: &Path) -> Self {
        #[cfg(not(target_os = "linux"))]
        let _ = path;
        Self {
            #[cfg(target_os = "linux")]
            directory: fs::File::open(path).ok(),
        }
    }

    /// Reads a listed file's stamp, or `None` once the file is gone.
    fn read(&self, path: &Path) -> Result<Option<FileStamp>, ObsidianStoreError> {
        match self.read_present(path) {
            Ok(stamp) => Ok(Some(stamp)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(read_error(error)),
        }
    }

    fn read_present(&self, path: &Path) -> std::io::Result<FileStamp> {
        #[cfg(target_os = "linux")]
        if let Some(directory) = &self.directory {
            let name = path.file_name().unwrap_or(path.as_os_str());
            let stat = rustix::fs::statat(directory, name, rustix::fs::AtFlags::empty())?;
            return Ok(FileStamp {
                length: stat.st_size.cast_unsigned(),
                modified: (stat.st_mtime, stat.st_mtime_nsec.cast_signed()),
                identity: (
                    stat.st_dev,
                    stat.st_ino,
                    stat.st_ctime,
                    stat.st_ctime_nsec.cast_signed(),
                ),
            });
        }
        fs::metadata(path).map(FileStamp::from)
    }
}

/// One folder's records, and whether the folder changed while they were read.
struct FolderRead {
    records: Vec<Arc<TaskSearchRecord>>,
    /// The folder's own stamp from before it was listed.
    stamp: Option<FileStamp>,
    /// A listed file was gone when it was read, such as after a move to the other folder.
    vanished: bool,
    /// A file replaced or rewritten while it was read, which `records` leaves out.
    changed: Option<PathBuf>,
}

impl FolderRead {
    fn is_settled(&self, path: &Path) -> bool {
        !self.vanished && self.changed.is_none() && self.stamp == directory_stamp(path)
    }
}

/// How a cached file's check went.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum FileCheck {
    Unchanged,
    Reloaded,
    /// The file vanished or changed while it was read.
    Raced,
}

/// What reading a listed file found.
enum ListedFile {
    Read(CachedFile),
    Vanished,
    Changed,
}

/// Reads both task folders until one pass finds neither changed while it read them, and leaves
/// out IDs that several files hold, in either folder. A task that moves to the other folder or
/// is replaced mid-pass makes another pass; the last pass leaves out files that vanished and
/// fails on a file that changed while it was read.
fn read_task_folders(
    task_directory: &Path,
    mut read_folder: impl FnMut(&Path, TaskFolder) -> Result<FolderRead, ObsidianStoreError>,
) -> Result<Vec<Arc<TaskSearchRecord>>, ObsidianStoreError> {
    let done_directory = TaskFolder::Done.path(task_directory);
    let mut pass = 1;
    loop {
        #[cfg(test)]
        tests::observe(tests::ReadStep::Folder(task_directory));
        let open = read_folder(task_directory, TaskFolder::Open)?;
        #[cfg(test)]
        tests::observe(tests::ReadStep::Folder(&done_directory));
        let done = read_folder(&done_directory, TaskFolder::Done)?;
        let settled = open.is_settled(task_directory) && done.is_settled(&done_directory);
        if settled || pass >= SEARCH_PASSES_MAX {
            if let Some(path) = open.changed.or(done.changed) {
                return Err(changed_error(&path));
            }
            let mut records = open.records;
            if !done.records.is_empty() {
                records.extend(done.records);
                order_records(&mut records);
            }
            drop_duplicate_ids(&mut records);
            return Ok(records);
        }
        pass += 1;
    }
}

fn directory_stamp(path: &Path) -> Option<FileStamp> {
    fs::metadata(path).ok().map(FileStamp::from)
}

impl SearchCache {
    #[cfg(test)]
    fn read(&self, path: &Path) -> Result<Vec<Arc<TaskSearchRecord>>, ObsidianStoreError> {
        self.read_task_directory(path)
    }

    /// Reads both task folders, as `read_task_folders` does, each cached on its own.
    fn read_task_directory(
        &self,
        task_directory: &Path,
    ) -> Result<Vec<Arc<TaskSearchRecord>>, ObsidianStoreError> {
        read_task_folders(task_directory, |path, folder| {
            self.read_folder(path, folder)
        })
    }

    fn read_folder(
        &self,
        path: &Path,
        folder: TaskFolder,
    ) -> Result<FolderRead, ObsidianStoreError> {
        let Ok(mut entries) = self.entries.lock() else {
            return scan(path, folder, None).map(|(_, read)| read);
        };
        let previous = entries
            .iter()
            .position(|entry| entry.path == path)
            .and_then(|index| entries.remove(index));
        let (directory, read) = refresh(path, folder, previous)?;
        if directory.bytes <= self.bytes_max {
            while entries.len() >= SEARCH_DIRECTORIES_MAX
                || entries
                    .iter()
                    .map(|entry| entry.bytes)
                    .sum::<usize>()
                    .saturating_add(directory.bytes)
                    > self.bytes_max
            {
                entries.pop_front();
            }
            entries.push_back(directory);
        }
        Ok(read)
    }

    fn contains(&self, path: &Path) -> bool {
        self.entries
            .lock()
            .is_ok_and(|entries| entries.iter().any(|entry| entry.path == path))
    }
}

fn refresh(
    path: &Path,
    folder: TaskFolder,
    previous: Option<Directory>,
) -> Result<(Directory, FolderRead), ObsidianStoreError> {
    let Some(mut previous) = previous else {
        return scan(path, folder, None);
    };
    let stamp = directory_stamp(path);
    if stamp.is_none() || stamp != previous.stamp {
        return scan(path, folder, Some(previous));
    }
    let metadata = MetadataReader::new(path);
    match refresh_files(&mut previous.files, &metadata)? {
        FileCheck::Unchanged => {}
        FileCheck::Reloaded => {
            previous.records = previous
                .files
                .values()
                .filter_map(|file| file.record.as_ref().map(Arc::clone))
                .collect();
            order_records(&mut previous.records);
            previous.bytes =
                directory_bytes(&previous.path, &previous.files, previous.records.capacity());
        }
        FileCheck::Raced => return scan(path, folder, Some(previous)),
    }
    let read = FolderRead {
        records: previous.records.clone(),
        stamp,
        vanished: false,
        changed: None,
    };
    Ok((previous, read))
}

fn refresh_files(
    files: &mut HashMap<PathBuf, CachedFile>,
    metadata: &MetadataReader,
) -> Result<FileCheck, ObsidianStoreError> {
    let workers = files
        .len()
        .div_ceil(512)
        .min(4)
        .min(std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get));
    if workers <= 1 {
        return files
            .iter_mut()
            .try_fold(FileCheck::Unchanged, |check, (path, cached)| {
                Ok(check.max(refresh_file(metadata, path, cached)?))
            });
    }
    let mut files: Vec<_> = files.iter_mut().collect();
    let chunk = files.len().div_ceil(workers);
    std::thread::scope(|scope| {
        let readers = files
            .chunks_mut(chunk)
            .map(|batch| {
                std::thread::Builder::new()
                    .name("pwf-search-check".into())
                    .spawn_scoped(scope, move || refresh_batch(metadata, batch))
                    .map_err(read_error)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let results: Vec<_> = readers
            .into_iter()
            .map(std::thread::ScopedJoinHandle::join)
            .collect();
        results
            .into_iter()
            .try_fold(FileCheck::Unchanged, |check, result| {
                let refreshed = result.map_err(|_| {
                    read_error(std::io::Error::other("task metadata worker panicked"))
                })??;
                Ok(check.max(refreshed))
            })
    })
}

fn refresh_batch(
    metadata: &MetadataReader,
    batch: &mut [(&PathBuf, &mut CachedFile)],
) -> Result<FileCheck, ObsidianStoreError> {
    batch
        .iter_mut()
        .try_fold(FileCheck::Unchanged, |check, (path, cached)| {
            Ok(check.max(refresh_file(metadata, path, cached)?))
        })
}

fn refresh_file(
    metadata: &MetadataReader,
    path: &Path,
    cached: &mut CachedFile,
) -> Result<FileCheck, ObsidianStoreError> {
    #[cfg(test)]
    tests::observe(tests::ReadStep::File(path));
    let Some(stamp) = metadata.read(path)? else {
        return Ok(FileCheck::Raced);
    };
    if stamp == cached.stamp {
        return Ok(FileCheck::Unchanged);
    }
    match read_cached_file(metadata, path, stamp)? {
        ListedFile::Read(file) => {
            *cached = file;
            Ok(FileCheck::Reloaded)
        }
        ListedFile::Vanished | ListedFile::Changed => Ok(FileCheck::Raced),
    }
}

fn scan(
    path: &Path,
    folder: TaskFolder,
    previous: Option<Directory>,
) -> Result<(Directory, FolderRead), ObsidianStoreError> {
    let stamp = directory_stamp(path);
    let mut previous = previous.map_or_default(|directory| directory.files);
    let mut files = HashMap::new();
    // The generated snapshot sits only at the top level of the task directory.
    let excluded = match folder {
        TaskFolder::Open => [
            project_snapshot_path(path),
            project_snapshot_backup_path(path),
        ],
        TaskFolder::Done => [None, None],
    };
    let entries = match fs::read_dir(path) {
        Ok(entries) => Some(entries),
        Err(error)
            if matches!(
                error.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            ) =>
        {
            None
        }
        Err(error) => return Err(read_error(error)),
    };
    let mut records = Vec::new();
    let mut vanished = false;
    let mut changed = None;
    let metadata = MetadataReader::new(path);
    for entry in entries.into_iter().flatten() {
        let entry = entry.map_err(read_error)?;
        let path = entry.path();
        if path.extension().is_none_or(|extension| extension != "md")
            || excluded.iter().flatten().any(|excluded| excluded == &path)
            || is_sync_artifact(&path)
        {
            continue;
        }
        #[cfg(test)]
        tests::observe(tests::ReadStep::File(&path));
        let Some(stamp) = metadata.read(&path)? else {
            vanished = true;
            continue;
        };
        let cached = match previous
            .remove(&path)
            .filter(|cached| cached.stamp == stamp)
        {
            Some(cached) => cached,
            None => match read_cached_file(&metadata, &path, stamp)? {
                ListedFile::Read(cached) => cached,
                ListedFile::Vanished => {
                    vanished = true;
                    continue;
                }
                ListedFile::Changed => {
                    changed.get_or_insert(path);
                    continue;
                }
            },
        };
        if let Some(record) = &cached.record {
            records.push(Arc::clone(record));
        }
        files.insert(path, cached);
    }
    order_records(&mut records);
    let bytes = directory_bytes(path, &files, records.capacity());
    let raced = vanished || changed.is_some();
    let directory = Directory {
        path: path.to_path_buf(),
        files,
        bytes,
        // The next read lists the folder again, since this one may have missed files.
        stamp: stamp.filter(|_| !raced),
        records: records.clone(),
    };
    let read = FolderRead {
        records,
        stamp,
        vanished,
        changed,
    };
    Ok((directory, read))
}

fn read_cached_file(
    metadata: &MetadataReader,
    path: &Path,
    stamp: FileStamp,
) -> Result<ListedFile, ObsidianStoreError> {
    #[cfg(test)]
    tests::observe(tests::ReadStep::Text(path));
    let file = match MarkdownFile::read_source(path).map_err(MarkdownFileError::into_io_error) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(ListedFile::Vanished);
        }
        Err(error) => return Err(read_error(error)),
    };
    match metadata.read(path)? {
        None => return Ok(ListedFile::Vanished),
        Some(current) if current != stamp => return Ok(ListedFile::Changed),
        Some(_) => {}
    }
    Ok(ListedFile::Read(CachedFile {
        stamp,
        record: parse_record(path, &file)?.map(Arc::new),
    }))
}

fn order_records(records: &mut [Arc<TaskSearchRecord>]) {
    records.sort_unstable_by(|left, right| {
        left.summary().id.cmp(&right.summary().id).then_with(|| {
            left.summary()
                .locator
                .as_path()
                .cmp(right.summary().locator.as_path())
        })
    });
}

/// Removes every record whose ID another record holds; `records` is in ID order.
fn drop_duplicate_ids(records: &mut Vec<Arc<TaskSearchRecord>>) {
    *records = records
        .chunk_by(|left, right| left.summary().id == right.summary().id)
        .filter_map(|group| match group {
            [record] => Some(Arc::clone(record)),
            _ => None,
        })
        .collect();
}

fn directory_bytes(
    path: &Path,
    files: &HashMap<PathBuf, CachedFile>,
    records_capacity: usize,
) -> usize {
    size_of::<Directory>()
        + path.as_os_str().len()
        + (files.capacity() + 1).next_power_of_two() * (size_of::<(PathBuf, CachedFile)>() + 1)
        + records_capacity * size_of::<Arc<TaskSearchRecord>>()
        + files
            .iter()
            .map(|(path, cached)| {
                path.capacity()
                    + cached
                        .record
                        .as_ref()
                        .map_or(0, |record| record_bytes(record))
            })
            .sum::<usize>()
}

fn parse_record(
    path: &Path,
    file: &MarkdownFile,
) -> Result<Option<TaskSearchRecord>, ObsidianStoreError> {
    let Some(frontmatter) =
        file.frontmatter_view()
            .map_err(|source| ObsidianStoreError::FrontmatterParse {
                path: path.to_path_buf(),
                property: "id",
                source,
            })?
    else {
        return Ok(None);
    };
    let Some((id, title)) = parse_task_metadata(path, &frontmatter)? else {
        return Ok(None);
    };
    let (summary, _) = task_summary_metadata(id, title, file, &frontmatter)?;
    TaskSearchRecord::try_new(summary, file.body())
        .map(Some)
        .map_err(Into::into)
}

fn record_bytes(record: &TaskSearchRecord) -> usize {
    size_of::<TaskSearchRecord>() + 2 * size_of::<usize>() + record.allocated_bytes()
}

fn read_error(source: std::io::Error) -> ObsidianStoreError {
    ObsidianStoreError::ReadTaskFile { source }
}

fn changed_error(path: &Path) -> ObsidianStoreError {
    read_error(std::io::Error::other(format!(
        "task changed while reading {}",
        path.display()
    )))
}

impl TaskSearchReader for ObsidianStore {
    type Error = ObsidianStoreError;

    fn read_search_records(
        &self,
        project: &Project,
    ) -> Result<Vec<Arc<TaskSearchRecord>>, Self::Error> {
        let path = self.tasks_path(project)?;
        if let Some(cache) = &self.search_cache {
            return cache.read_task_directory(&path);
        }
        read_task_folders(&path, |path, folder| {
            scan(path, folder, None).map(|(_, read)| read)
        })
    }
}

impl ObsidianStore {
    /// Refreshes a previously searched directory after the existing task watcher observes a write.
    pub fn refresh_search_records(&self, project: &Project) -> Result<(), ObsidianStoreError> {
        let path = self.tasks_path(project)?;
        if let Some(cache) = &self.search_cache
            && cache.contains(&path)
        {
            cache.read_task_directory(&path)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    /// A point in a search read where a test changes the task directory, as a concurrent writer
    /// would.
    #[derive(Clone, Copy, Debug)]
    pub(super) enum ReadStep<'a> {
        /// Before a folder is listed or checked.
        Folder(&'a Path),
        /// After a folder listed a file, before its metadata is read.
        File(&'a Path),
        /// After a file's metadata is read, before its text is.
        Text(&'a Path),
    }

    type ReadStepHook = Box<dyn FnMut(ReadStep<'_>)>;

    thread_local! {
        static READ_STEP_HOOK: RefCell<Option<ReadStepHook>> = const { RefCell::new(None) };
    }

    pub(super) fn observe(step: ReadStep<'_>) {
        READ_STEP_HOOK.with_borrow_mut(|hook| {
            if let Some(hook) = hook {
                hook(step);
            }
        });
    }

    /// Runs `hook` at each read step on this thread until the guard drops.
    fn on_read_step(hook: impl FnMut(ReadStep<'_>) + 'static) -> impl Drop {
        READ_STEP_HOOK.set(Some(Box::new(hook)));
        std::mem::DropGuard::new((), |()| READ_STEP_HOOK.set(None))
    }

    fn source(id: &str, title: &str) -> String {
        format!("---\nid: {id}\ntitle: {title}\nstatus: active\n---\n\nSearch the body.\n")
    }

    fn titles(records: &[Arc<TaskSearchRecord>]) -> Vec<&str> {
        records
            .iter()
            .map(|record| record.summary().title.as_ref())
            .collect()
    }

    /// Replaces `path` the way an editor's atomic save does.
    fn replace(path: &Path, text: &str) {
        let staged = path.with_extension("staged");
        fs::write(&staged, text).unwrap();
        fs::rename(&staged, path).unwrap();
    }

    fn rename(from: &Path, to: &Path) {
        fs::rename(from, to).unwrap();
    }

    #[test]
    fn files_removed_after_listing_are_left_out() {
        let directory = tempfile::tempdir().unwrap();
        let kept = directory.path().join("FOO-0001.md");
        let removed = directory.path().join("FOO-0002.md");
        fs::write(&kept, source("FOO-0001", "kept")).unwrap();
        fs::write(&removed, source("FOO-0002", "removed")).unwrap();
        let cache = SearchCache::default();
        let target = removed.clone();
        let _hook = on_read_step(move |step| {
            if let ReadStep::File(path) = step
                && path == target
            {
                let _ = fs::remove_file(path);
            }
        });
        assert_eq!(titles(&cache.read(directory.path()).unwrap()), ["kept"]);
    }

    #[test]
    fn cached_files_removed_before_their_check_are_left_out() {
        let directory = tempfile::tempdir().unwrap();
        let kept = directory.path().join("FOO-0001.md");
        let removed = directory.path().join("FOO-0002.md");
        fs::write(&kept, source("FOO-0001", "kept")).unwrap();
        fs::write(&removed, source("FOO-0002", "removed")).unwrap();
        let cache = SearchCache::default();
        assert_eq!(cache.read(directory.path()).unwrap().len(), 2);
        let target = removed.clone();
        let _hook = on_read_step(move |step| {
            if let ReadStep::File(path) = step
                && path == target
            {
                let _ = fs::remove_file(path);
            }
        });
        assert_eq!(titles(&cache.read(directory.path()).unwrap()), ["kept"]);
    }

    /// Reads a task directory whose done task moves to the open folder at the step `due` picks,
    /// given the step and the task's file in `done/`.
    fn assert_found_after_reopening_at(due: fn(ReadStep<'_>, &Path) -> bool) {
        let directory = tempfile::tempdir().unwrap();
        let done = TaskFolder::Done.path(directory.path());
        fs::create_dir(&done).unwrap();
        let filed = done.join("FOO-0001.md");
        let reopened = directory.path().join("FOO-0001.md");
        fs::write(&filed, source("FOO-0001", "reopened")).unwrap();
        let cache = SearchCache::default();
        let (from, to) = (filed.clone(), reopened.clone());
        let _hook = on_read_step(move |step| {
            if due(step, &from) && from.exists() {
                rename(&from, &to);
            }
        });
        let records = cache.read(directory.path()).unwrap();
        assert_eq!(titles(&records), ["reopened"]);
        assert_eq!(records[0].summary().locator.as_path(), reopened);
    }

    #[test]
    fn tasks_moved_to_the_other_folder_after_listing_are_found_where_they_land() {
        assert_found_after_reopening_at(
            |step, filed| matches!(step, ReadStep::File(path) if path == filed),
        );
    }

    #[test]
    fn tasks_moved_to_a_folder_already_read_are_found_where_they_land() {
        assert_found_after_reopening_at(
            |step, filed| matches!(step, ReadStep::Folder(path) if Some(path) == filed.parent()),
        );
    }

    #[test]
    fn files_replaced_while_read_are_read_again() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("FOO-0001.md");
        fs::write(&path, source("FOO-0001", "first")).unwrap();
        let cache = SearchCache::default();
        let mut replaced = false;
        let _hook = on_read_step(move |step| {
            if let ReadStep::Text(path) = step
                && !replaced
            {
                replace(path, &source("FOO-0001", "saved"));
                replaced = true;
            }
        });
        assert_eq!(titles(&cache.read(directory.path()).unwrap()), ["saved"]);
    }

    #[test]
    fn files_replaced_during_every_pass_fail_the_read() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("FOO-0001.md");
        fs::write(&path, source("FOO-0001", "first")).unwrap();
        let cache = SearchCache::default();
        let _hook = on_read_step(move |step| {
            if let ReadStep::Text(path) = step {
                replace(path, &source("FOO-0001", "saved"));
            }
        });
        assert!(matches!(
            cache.read(directory.path()),
            Err(ObsidianStoreError::ReadTaskFile { source }) if source.to_string().contains("changed")
        ));
    }

    #[test]
    fn cache_reconciles_edits_replacements_and_membership_without_waiting_for_events() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("task.md");
        fs::write(&path, source("FOO-0001", "first")).unwrap();
        let cache = SearchCache::default();
        let before = cache.read(directory.path()).unwrap();
        let warm = cache.read(directory.path()).unwrap();
        assert!(Arc::ptr_eq(&before[0], &warm[0]));
        fs::write(&path, source("FOO-0001", "other")).unwrap();
        let edited = cache.read(directory.path()).unwrap();
        assert_eq!(edited[0].summary().title, "other");
        assert!(!Arc::ptr_eq(&before[0], &edited[0]));
        let replacement = directory.path().join("replacement");
        fs::write(&replacement, source("FOO-0002", "saved")).unwrap();
        fs::rename(&replacement, &path).unwrap();
        assert_eq!(
            cache.read(directory.path()).unwrap()[0]
                .summary()
                .id
                .as_ref(),
            "FOO-0002"
        );
        fs::write(
            directory.path().join("added.md"),
            source("FOO-0003", "added"),
        )
        .unwrap();
        assert_eq!(cache.read(directory.path()).unwrap().len(), 2);
        fs::remove_file(&path).unwrap();
        assert_eq!(
            cache.read(directory.path()).unwrap()[0]
                .summary()
                .id
                .as_ref(),
            "FOO-0003"
        );
        fs::write(
            directory.path().join("duplicate.md"),
            source("FOO-0003", "copy"),
        )
        .unwrap();
        assert!(cache.read(directory.path()).unwrap().is_empty());
        fs::remove_file(directory.path().join("duplicate.md")).unwrap();
        assert_eq!(cache.read(directory.path()).unwrap().len(), 1);
        fs::write(directory.path().join("added.md"), "---\nid: invalid\n---\n").unwrap();
        assert!(cache.read(directory.path()).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn same_size_edits_with_restored_mtime_are_fresh() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("task.md");
        fs::write(&path, source("FOO-0001", "first")).unwrap();
        let modified = fs::metadata(&path).unwrap().modified().unwrap();
        let cache = SearchCache::default();
        cache.read(directory.path()).unwrap();
        fs::write(&path, source("FOO-0001", "other")).unwrap();
        fs::File::open(&path)
            .unwrap()
            .set_times(fs::FileTimes::new().set_modified(modified))
            .unwrap();
        assert_eq!(
            cache.read(directory.path()).unwrap()[0].summary().title,
            "other"
        );
    }

    #[test]
    fn large_directory_checks_refresh_changed_files_and_propagate_read_errors() {
        let root = tempfile::tempdir().unwrap();
        for number in 1..=513 {
            let id = format!("FOO-{number:04}");
            fs::write(
                root.path().join(format!("{id}.md")),
                source(&id, "original"),
            )
            .unwrap();
        }
        let cache = SearchCache::default();
        let original = cache.read(root.path()).unwrap();
        let warm = cache.read(root.path()).unwrap();
        assert!(
            original
                .iter()
                .zip(&warm)
                .all(|(left, right)| Arc::ptr_eq(left, right))
        );
        for number in [1, 257, 513] {
            let id = format!("FOO-{number:04}");
            fs::write(root.path().join(format!("{id}.md")), source(&id, "edited")).unwrap();
        }
        let refreshed = cache.read(root.path()).unwrap();
        for (index, record) in refreshed.iter().enumerate() {
            let changed = [0, 256, 512].contains(&index);
            assert_eq!(
                record.summary().title,
                if changed { "edited" } else { "original" }
            );
            assert_eq!(Arc::ptr_eq(record, &original[index]), !changed);
        }
        fs::write(root.path().join("FOO-0257.md"), "---\nid: broken\n---\n").unwrap();
        assert!(cache.read(root.path()).is_err());
        fs::write(
            root.path().join("FOO-0257.md"),
            source("FOO-0257", "repaired"),
        )
        .unwrap();
        assert_eq!(
            cache.read(root.path()).unwrap()[256].summary().title,
            "repaired"
        );
    }

    #[test]
    fn directory_eviction_preserves_live_snapshots() {
        let root = tempfile::tempdir().unwrap();
        let cache = SearchCache::default();
        let mut retained = Vec::new();
        for index in 0..=SEARCH_DIRECTORIES_MAX {
            let directory = root.path().join(index.to_string());
            fs::create_dir(&directory).unwrap();
            fs::write(directory.join("task.md"), source("FOO-0001", "first")).unwrap();
            retained.push(cache.read(&directory).unwrap());
        }
        assert!(!cache.contains(&root.path().join("0")));
        assert_eq!(cache.entries.lock().unwrap().len(), SEARCH_DIRECTORIES_MAX);
        assert_eq!(retained[0][0].summary().title, "first");
    }

    #[test]
    fn oversized_directories_search_fresh_without_retaining_text() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("task.md");
        fs::write(&path, source("FOO-0001", "first")).unwrap();
        let cache = SearchCache {
            bytes_max: 1,
            ..Default::default()
        };
        let first = cache.read(root.path()).unwrap();
        assert_eq!(first.len(), 1);
        assert!(!cache.contains(root.path()));
        fs::write(&path, source("FOO-0001", "other")).unwrap();
        let next = cache.read(root.path()).unwrap();
        assert_eq!(next[0].summary().title, "other");
        assert!(!cache.contains(root.path()));
    }
}
