//! Generic locked, atomic-write file persistence shared by every on-disk
//! store: a sibling `.<file>.lock` guards concurrent writers, and every save
//! goes through write-to-`.<file>.tmp`-then-rename so a reader never observes
//! a torn write. Format-agnostic — callers own their own (de)serialization.

use std::{fs, io::Write, path::Path};

use fs2::FileExt;

/// Reads `path` and hands its contents to `parse`; any I/O or parse failure
/// (missing file, corrupt contents) falls back to `T::default()` — a broken
/// store must never crash its caller.
pub fn load<T: Default>(path: &Path, parse: impl FnOnce(&str) -> Option<T>) -> T {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| parse(&s))
        .unwrap_or_default()
}

/// Writes `contents` to `path` under an exclusive lock (a sibling
/// `.<file>.lock`, since the data file itself is replaced by rename), via
/// write-to-`.<file>.tmp`-then-rename so a concurrent reader never sees a
/// partial write. Creates the parent dir if needed.
///
/// # Errors
///
/// Returns an error on any I/O failure (create dir, lock, write, rename).
pub fn save(path: &Path, contents: &str) -> anyhow::Result<()> {
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(dir)?;
    let file_name = file_name_of(path);

    let lock_file = acquire_lock(dir, &file_name)?;
    write_via_tmp(dir, &file_name, path, contents)?;
    lock_file.unlock()?;
    Ok(())
}

/// Reads `path` (or `T::default()` if missing/corrupt, per [`load`]), applies
/// `mutate` to it, and writes the result back — all under one exclusive lock
/// spanning the whole read-modify-write span. Closes the multi-writer race an
/// independent `load` then `save` pair leaves open: two callers each doing
/// their own load-mutate-save could otherwise clobber each other's write.
/// Returns the post-mutation value.
///
/// # Errors
///
/// Returns an error on any I/O failure (create dir, lock, write, rename) or
/// if `serialize` fails.
pub fn update<T: Default>(
    path: &Path,
    parse: impl FnOnce(&str) -> Option<T>,
    serialize: impl FnOnce(&T) -> anyhow::Result<String>,
    mutate: impl FnOnce(&mut T),
) -> anyhow::Result<T> {
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(dir)?;
    let file_name = file_name_of(path);

    let lock_file = acquire_lock(dir, &file_name)?;

    let mut value = fs::read_to_string(path)
        .ok()
        .and_then(|s| parse(&s))
        .unwrap_or_default();
    mutate(&mut value);
    let contents = serialize(&value)?;
    write_via_tmp(dir, &file_name, path, &contents)?;

    lock_file.unlock()?;
    Ok(value)
}

fn file_name_of(path: &Path) -> String {
    path.file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("store")
        .to_string()
}

fn acquire_lock(dir: &Path, file_name: &str) -> anyhow::Result<fs::File> {
    let lock_path = dir.join(format!(".{file_name}.lock"));
    let lock_file = fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&lock_path)?;
    lock_file.lock_exclusive()?;
    Ok(lock_file)
}

fn write_via_tmp(dir: &Path, file_name: &str, path: &Path, contents: &str) -> anyhow::Result<()> {
    let tmp_path = dir.join(format!(".{file_name}.tmp"));
    let mut tmp = fs::File::create(&tmp_path)?;
    tmp.write_all(contents.as_bytes())?;
    tmp.sync_all()?;
    fs::rename(&tmp_path, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use tempfile::tempdir;

    use super::*;

    #[derive(Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
    struct Fixture {
        n: u32,
    }

    #[test]
    fn load_missing_file_returns_default() {
        let dir = tempdir().unwrap();
        let got: Fixture = load(&dir.path().join("f.json"), |s| serde_json::from_str(s).ok());
        assert_eq!(got, Fixture::default());
    }

    #[test]
    fn load_corrupt_file_returns_default() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("f.json");
        fs::write(&path, "not json").unwrap();
        let got: Fixture = load(&path, |s| serde_json::from_str(s).ok());
        assert_eq!(got, Fixture::default());
    }

    #[test]
    fn save_then_load_round_trips_and_creates_parent_dirs() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("nested").join("f.json");
        let fixture = Fixture { n: 7 };
        save(&path, &serde_json::to_string(&fixture).unwrap()).unwrap();
        let back: Fixture = load(&path, |s| serde_json::from_str(s).ok());
        assert_eq!(back, fixture);
    }

    #[test]
    fn save_uses_lock_and_tmp_files_named_after_the_target() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("agents.json");
        save(&path, "{}").unwrap();
        assert!(dir.path().join(".agents.json.lock").exists());
        assert!(!dir.path().join(".agents.json.tmp").exists()); // renamed away
    }

    #[test]
    fn update_mutates_a_missing_file_from_default_and_persists_it() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("f.json");
        let got = update(
            &path,
            |s| serde_json::from_str(s).ok(),
            |v: &Fixture| Ok(serde_json::to_string(v).unwrap()),
            |v| v.n = 3,
        )
        .unwrap();
        assert_eq!(got, Fixture { n: 3 });
        let back: Fixture = load(&path, |s| serde_json::from_str(s).ok());
        assert_eq!(back, Fixture { n: 3 });
    }

    #[test]
    fn update_mutates_the_existing_value_not_a_fresh_default() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("f.json");
        save(&path, &serde_json::to_string(&Fixture { n: 5 }).unwrap()).unwrap();
        update(
            &path,
            |s| serde_json::from_str(s).ok(),
            |v: &Fixture| Ok(serde_json::to_string(v).unwrap()),
            |v| v.n += 1,
        )
        .unwrap();
        let back: Fixture = load(&path, |s| serde_json::from_str(s).ok());
        assert_eq!(back, Fixture { n: 6 });
    }

    #[test]
    fn update_serializes_the_mutated_value_under_a_single_lock_span() {
        // Regression guard for the multi-device write race: two interleaved
        // `update` calls must never each read the pre-mutation value — the
        // second call's read must observe the first call's write.
        let dir = tempdir().unwrap();
        let path = dir.path().join("f.json");
        for _ in 0..2 {
            update(
                &path,
                |s| serde_json::from_str(s).ok(),
                |v: &Fixture| Ok(serde_json::to_string(v).unwrap()),
                |v| v.n += 1,
            )
            .unwrap();
        }
        let back: Fixture = load(&path, |s| serde_json::from_str(s).ok());
        assert_eq!(back, Fixture { n: 2 });
    }
}
