//! File-backed adapter for the tracked-agents store: locked atomic JSON
//! persistence at the XDG state path, plus the repo-debug symlink.

use std::{
    fs,
    path::{Path, PathBuf},
};

use application::ports::AgentsRepo;
use domain::tracking::AgentsStore;

/// The production [`AgentsRepo`]: JSON at a fixed path via the locked
/// atomic store.
#[derive(Debug, Clone)]
pub struct FileAgentsRepo {
    pub path: PathBuf,
}

impl AgentsRepo for FileAgentsRepo {
    fn load(&self) -> AgentsStore {
        load(&self.path)
    }

    fn save(&self, store: &AgentsStore) -> anyhow::Result<()> {
        save(&self.path, store)
    }

    fn update(&self, mutate: &mut dyn FnMut(&mut AgentsStore)) -> anyhow::Result<AgentsStore> {
        crate::atomic_store::update(
            &self.path,
            |s| serde_json::from_str(s).ok(),
            |store| Ok(serde_json::to_string_pretty(store)?),
            mutate,
        )
    }
}

/// The real platform state root: `$XDG_STATE_HOME`, else `~/.local/state`.
/// `None` only on a platform with no home directory.
pub fn real_state_root() -> Option<PathBuf> {
    dirs::state_dir()
}

/// The tracked-agents store path under an arbitrary state root.
pub fn state_path_in(root: &Path) -> PathBuf {
    root.join("sapp-phone-app").join("agents.json")
}

/// Resolves the canonical store path: `$XDG_STATE_HOME/sapp-phone-app/agents.json`,
/// falling back to `~/.local/state/sapp-phone-app/agents.json`. `None` only on
/// a platform with no resolvable home/state dir.
pub fn default_state_path() -> Option<PathBuf> {
    real_state_root().map(|d| state_path_in(&d))
}

/// Loads the store at `path`, or an empty default if it doesn't exist yet or
/// fails to parse — a corrupt store must never crash the hook or the server.
pub fn load(path: &Path) -> AgentsStore {
    crate::atomic_store::load(path, |s| serde_json::from_str(s).ok())
}

/// Writes `store` to `path` under an exclusive lock (a sibling `.lock` file,
/// since the data file itself gets replaced by rename), via
/// write-to-temp-then-rename so a concurrent reader never sees a partial
/// write. Creates the parent dir if needed.
///
/// # Errors
///
/// Returns an error on any I/O failure (create dir, lock, write, rename).
pub fn save(path: &Path, store: &AgentsStore) -> anyhow::Result<()> {
    crate::atomic_store::save(path, &serde_json::to_string_pretty(store)?)
}

/// Idempotently ensures `repo_run_dir/agents.json` is a symlink pointing at
/// `canonical` — self-healing (creates if missing, repoints if stale), so
/// `cat .run/agents.json` always works from the repo checkout.
///
/// # Errors
///
/// Returns an error only if creating the parent dir or the symlink fails.
pub fn ensure_debug_symlink(repo_run_dir: &Path, canonical: &Path) -> std::io::Result<()> {
    fs::create_dir_all(repo_run_dir)?;
    let link = repo_run_dir.join("agents.json");
    if let Ok(target) = fs::read_link(&link)
        && target == canonical
    {
        return Ok(());
    }
    let _ = fs::remove_file(&link);
    std::os::unix::fs::symlink(canonical, &link)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use domain::tracking::apply_session_start;
    use tempfile::tempdir;
    use time::macros::datetime;

    use super::*;

    #[test]
    fn load_pre_identity_store_defaults_the_new_fields() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("agents.json");
        fs::write(
            &path,
            r#"{"version":1,"sessions":{"cfg":{"agent":"claude","cwd":"/repo",
                "started_at":"2026-07-01T09:00:00Z","last_seen":"2026-07-01T09:00:00Z",
                "turn_count":1,"status":"running","ended_at":null}}}"#,
        )
        .unwrap();
        let store = load(&path);
        let r = &store.sessions["cfg"];
        assert_eq!(r.session_id, None);
        assert_eq!(r.title, None);
    }

    #[test]
    fn load_missing_file_returns_default() {
        let dir = tempdir().unwrap();
        let store = load(&dir.path().join("agents.json"));
        assert_eq!(store, AgentsStore::default());
    }

    #[test]
    fn load_corrupt_file_returns_default() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("agents.json");
        fs::write(&path, "not json").unwrap();
        let store = load(&path);
        assert_eq!(store, AgentsStore::default());
    }

    #[test]
    fn save_then_load_round_trips_and_creates_parent_dirs() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("nested").join("agents.json");
        let mut store = AgentsStore::default();
        apply_session_start(
            &mut store,
            "cfg",
            "/repo",
            "startup",
            datetime!(2026 - 07 - 01 09:00:00 UTC),
        );
        save(&path, &store).unwrap();
        let back = load(&path);
        assert_eq!(back, store);
    }

    #[test]
    fn repo_update_applies_the_mutation_atomically() {
        let dir = tempdir().unwrap();
        let repo = FileAgentsRepo {
            path: dir.path().join("agents.json"),
        };
        let got = repo
            .update(&mut |store| {
                apply_session_start(
                    store,
                    "cfg",
                    "/repo",
                    "startup",
                    datetime!(2026 - 07 - 01 09:00:00 UTC),
                );
            })
            .unwrap();
        assert!(got.sessions.contains_key("cfg"));
        assert!(repo.load().sessions.contains_key("cfg"));
    }

    #[test]
    fn concurrent_saves_never_corrupt_the_file() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("agents.json");
        let (path_a, path_b) = (path.clone(), path.clone());
        let a = std::thread::spawn(move || {
            let mut s = AgentsStore::default();
            apply_session_start(
                &mut s,
                "a",
                "/repo-a",
                "startup",
                datetime!(2026 - 07 - 01 09:00:00 UTC),
            );
            for _ in 0..20 {
                save(&path_a, &s).unwrap();
            }
        });
        let b = std::thread::spawn(move || {
            let mut s = AgentsStore::default();
            apply_session_start(
                &mut s,
                "b",
                "/repo-b",
                "startup",
                datetime!(2026 - 07 - 01 09:00:00 UTC),
            );
            for _ in 0..20 {
                save(&path_b, &s).unwrap();
            }
        });
        a.join().unwrap();
        b.join().unwrap();
        // A torn/interleaved write would fail to parse; either writer "winning"
        // outright is fine — that's what the loaded default() guard is for.
        let final_store = load(&path);
        assert!(final_store.sessions.contains_key("a") || final_store.sessions.contains_key("b"));
    }

    #[test]
    fn ensure_debug_symlink_creates_and_is_idempotent() {
        let repo_dir = tempdir().unwrap();
        let canonical = tempdir().unwrap().path().join("agents.json");
        let run_dir = repo_dir.path().join(".run");
        ensure_debug_symlink(&run_dir, &canonical).unwrap();
        ensure_debug_symlink(&run_dir, &canonical).unwrap();
        let link = run_dir.join("agents.json");
        assert_eq!(fs::read_link(&link).unwrap(), canonical);
    }

    #[test]
    fn ensure_debug_symlink_repoints_a_stale_link() {
        let repo_dir = tempdir().unwrap();
        let old_target = tempdir().unwrap().path().join("old.json");
        let new_target = tempdir().unwrap().path().join("agents.json");
        let run_dir = repo_dir.path().join(".run");
        ensure_debug_symlink(&run_dir, &old_target).unwrap();
        ensure_debug_symlink(&run_dir, &new_target).unwrap();
        let link = run_dir.join("agents.json");
        assert_eq!(fs::read_link(&link).unwrap(), new_target);
    }

    #[test]
    fn state_path_in_appends_the_canonical_store_path() {
        assert_eq!(
            state_path_in(std::path::Path::new("/tmp/root")),
            std::path::PathBuf::from("/tmp/root/sapp-phone-app/agents.json")
        );
    }
}
