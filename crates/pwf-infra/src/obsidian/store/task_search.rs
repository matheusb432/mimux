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
    MarkdownFile, identity::parse_task_metadata, project_snapshot_backup_path,
    project_snapshot_path, sync_artifact::is_sync_artifact, task_folder::TaskFolder,
};

const SEARCH_BYTES_MAX: usize = 64 * 1024 * 1024;
const SEARCH_DIRECTORIES_MAX: usize = 256;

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

#[derive(PartialEq, Eq)]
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

    fn read(&self, path: &Path) -> Result<FileStamp, ObsidianStoreError> {
        #[cfg(target_os = "linux")]
        if let Some(directory) = &self.directory {
            let name = path.file_name().unwrap_or(path.as_os_str());
            let stat = rustix::fs::statat(directory, name, rustix::fs::AtFlags::empty())
                .map_err(|error| read_error(error.into()))?;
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
        fs::metadata(path).map(FileStamp::from).map_err(read_error)
    }
}

impl SearchCache {
    #[cfg(test)]
    fn read(&self, path: &Path) -> Result<Vec<Arc<TaskSearchRecord>>, ObsidianStoreError> {
        self.read_folder(path, TaskFolder::Open)
    }

    /// Reads both task folders, each cached on its own, and rejects an ID present in both.
    fn read_task_directory(
        &self,
        task_directory: &Path,
    ) -> Result<Vec<Arc<TaskSearchRecord>>, ObsidianStoreError> {
        let mut records = self.read_folder(task_directory, TaskFolder::Open)?;
        let done = self.read_folder(&TaskFolder::Done.path(task_directory), TaskFolder::Done)?;
        if !done.is_empty() {
            records.extend(done);
            order_records(&mut records)?;
        }
        Ok(records)
    }

    fn read_folder(
        &self,
        path: &Path,
        folder: TaskFolder,
    ) -> Result<Vec<Arc<TaskSearchRecord>>, ObsidianStoreError> {
        let Ok(mut entries) = self.entries.lock() else {
            return scan(path, folder, None).map(|(_, records)| records);
        };
        let previous = entries
            .iter()
            .position(|entry| entry.path == path)
            .and_then(|index| entries.remove(index));
        let (directory, records) = refresh(path, folder, previous)?;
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
        Ok(records)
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
) -> Result<(Directory, Vec<Arc<TaskSearchRecord>>), ObsidianStoreError> {
    let Some(mut previous) = previous else {
        return scan(path, folder, None);
    };
    let stamp = fs::metadata(path).ok().map(FileStamp::from);
    if stamp.is_none() || stamp != previous.stamp {
        return scan(path, folder, Some(previous));
    }
    let metadata = MetadataReader::new(path);
    let changed = refresh_files(&mut previous.files, &metadata)?;
    if changed {
        previous.records = previous
            .files
            .values()
            .filter_map(|file| file.record.as_ref().map(Arc::clone))
            .collect();
        order_records(&mut previous.records)?;
        previous.bytes =
            directory_bytes(&previous.path, &previous.files, previous.records.capacity());
    }
    let records = previous.records.clone();
    Ok((previous, records))
}

fn refresh_files(
    files: &mut HashMap<PathBuf, CachedFile>,
    metadata: &MetadataReader,
) -> Result<bool, ObsidianStoreError> {
    let workers = files
        .len()
        .div_ceil(512)
        .min(4)
        .min(std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get));
    if workers <= 1 {
        return files.iter_mut().try_fold(false, |changed, (path, cached)| {
            Ok(refresh_file(metadata, path, cached)? || changed)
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
        results.into_iter().try_fold(false, |changed, result| {
            let refreshed = result.map_err(|_| {
                read_error(std::io::Error::other("task metadata worker panicked"))
            })??;
            Ok(refreshed || changed)
        })
    })
}

fn refresh_batch(
    metadata: &MetadataReader,
    batch: &mut [(&PathBuf, &mut CachedFile)],
) -> Result<bool, ObsidianStoreError> {
    batch.iter_mut().try_fold(false, |changed, (path, cached)| {
        Ok(refresh_file(metadata, path, cached)? || changed)
    })
}

fn refresh_file(
    metadata: &MetadataReader,
    path: &Path,
    cached: &mut CachedFile,
) -> Result<bool, ObsidianStoreError> {
    let stamp = metadata.read(path)?;
    if stamp == cached.stamp {
        return Ok(false);
    }
    *cached = read_cached_file(metadata, path, stamp)?;
    Ok(true)
}

fn scan(
    path: &Path,
    folder: TaskFolder,
    previous: Option<Directory>,
) -> Result<(Directory, Vec<Arc<TaskSearchRecord>>), ObsidianStoreError> {
    let stamp = fs::metadata(path).ok().map(FileStamp::from);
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
        let stamp = metadata.read(&path)?;
        let cached = match previous
            .remove(&path)
            .filter(|cached| cached.stamp == stamp)
        {
            Some(cached) => cached,
            None => read_cached_file(&metadata, &path, stamp)?,
        };
        if let Some(record) = &cached.record {
            records.push(Arc::clone(record));
        }
        files.insert(path, cached);
    }
    order_records(&mut records)?;
    let bytes = directory_bytes(path, &files, records.capacity());
    let directory = Directory {
        path: path.to_path_buf(),
        files,
        bytes,
        stamp,
        records: records.clone(),
    };
    Ok((directory, records))
}

fn read_cached_file(
    metadata: &MetadataReader,
    path: &Path,
    stamp: FileStamp,
) -> Result<CachedFile, ObsidianStoreError> {
    let record = read_record(path)?;
    if metadata.read(path)? != stamp {
        return Err(read_error(std::io::Error::other(format!(
            "task changed while reading {}",
            path.display()
        ))));
    }
    Ok(CachedFile {
        stamp,
        record: record.map(Arc::new),
    })
}

fn order_records(records: &mut [Arc<TaskSearchRecord>]) -> Result<(), ObsidianStoreError> {
    records.sort_unstable_by(|left, right| {
        left.summary().id.cmp(&right.summary().id).then_with(|| {
            left.summary()
                .locator
                .as_path()
                .cmp(right.summary().locator.as_path())
        })
    });
    for pair in records.windows(2) {
        if pair[0].summary().id == pair[1].summary().id {
            return Err(ObsidianStoreError::DuplicateTaskId {
                id: pair[0].summary().id.clone(),
                paths: pair
                    .iter()
                    .map(|record| record.summary().locator.as_path().to_path_buf())
                    .collect(),
            });
        }
    }
    Ok(())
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

fn read_record(path: &Path) -> Result<Option<TaskSearchRecord>, ObsidianStoreError> {
    let file =
        MarkdownFile::read_source(path).map_err(|error| read_error(error.into_io_error()))?;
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
    let (summary, _) = task_summary_metadata(id, title, &file, &frontmatter)?;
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
        let mut records = scan(&path, TaskFolder::Open, None)?.1;
        records.extend(scan(&TaskFolder::Done.path(&path), TaskFolder::Done, None)?.1);
        order_records(&mut records)?;
        Ok(records)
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
    use super::*;

    fn source(id: &str, title: &str) -> String {
        format!("---\nid: {id}\ntitle: {title}\nstatus: active\n---\n\nSearch the body.\n")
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
        assert!(matches!(
            cache.read(directory.path()),
            Err(ObsidianStoreError::DuplicateTaskId { .. })
        ));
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
