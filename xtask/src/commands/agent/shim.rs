// Ports: scripts/sapp-shim.sh + scripts/sapp-shim.lib.sh (SSH-0033 / R1d shim).
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    process,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result, bail};

/// Arguments for `agent shim`.
#[derive(clap::Args)]
pub struct ShimArgs {
    /// Session name; hardlink target: `.run/sessions/<name>.ndjson`.
    #[arg(long)]
    pub session: String,

    /// The wrapped agent command and its flags (everything after `--`).
    #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
    pub agent_cmd: Vec<String>,
}

/// How long to poll for a new Claude transcript before giving up.
const DISCOVER_TIMEOUT_SECS: u64 = 20;

/// Override the discover timeout (seconds) via this env var; intended as a test/CI seam to avoid
/// blocking on the full 20s poll window.
const DISCOVER_TIMEOUT_ENV: &str = "SAPP_SHIM_DISCOVER_TIMEOUT_SECS";

/// Watch `CLAUDE_HOME/projects` for a new transcript, launch the wrapped agent, hardlink
/// the discovered transcript to `.run/sessions/<name>.ndjson`, wait, and report.
///
/// Ports the orchestration loop from `sapp-shim.sh`.
pub fn exec(args: &ShimArgs, repo_root: &Path) -> Result<()> {
    let session = &args.session;
    let agent_cmd = &args.agent_cmd;

    if agent_cmd.is_empty() {
        bail!("sapp-shim: agent command is empty — pass the wrapped command after --");
    }

    let cwd = std::env::current_dir().context("cannot determine cwd")?;
    let claude_home = std::env::var("CLAUDE_HOME").unwrap_or_else(|_| {
        std::env::var("HOME")
            .map(|h| format!("{h}/.claude"))
            .unwrap_or_default()
    });

    let cwd_str = cwd.to_string_lossy();
    let proj_dir = PathBuf::from(claude_project_dir(&cwd_str, &claude_home));
    let ndjson = session_ndjson_path(repo_root, session);

    fs::create_dir_all(ndjson.parent().unwrap_or(repo_root))
        .context("failed to create .run/sessions/")?;

    // Snapshot files that exist before the agent launches.
    let before = list_jsonl_files(&proj_dir);

    let discover_timeout_secs: u64 = std::env::var(DISCOVER_TIMEOUT_ENV)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(DISCOVER_TIMEOUT_SECS);

    // Watcher: discover the new transcript concurrently with the agent run.
    let discovered: Arc<Mutex<Option<PathBuf>>> = Arc::new(Mutex::new(None));
    let disc_clone = Arc::clone(&discovered);
    let proj_dir_clone = proj_dir.clone();
    let ndjson_clone = ndjson.clone();

    let watcher = thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(discover_timeout_secs);
        let before_refs: Vec<&str> = before.iter().map(String::as_str).collect();
        while Instant::now() < deadline {
            let after = list_jsonl_files(&proj_dir_clone);
            let after_refs: Vec<&str> = after.iter().map(String::as_str).collect();
            if let Some(new_name) = select_new_transcript(&before_refs, &after_refs) {
                let target = proj_dir_clone.join(new_name);
                let _ = fs::remove_file(&ndjson_clone);
                // Use same_volume to guard the hardlink attempt; fall back to copy.
                #[cfg(unix)]
                {
                    let ndjson_dir = ndjson_clone.parent().unwrap_or_else(|| Path::new("/"));
                    if !same_volume(&target, ndjson_dir)
                        || fs::hard_link(&target, &ndjson_clone).is_err()
                    {
                        let _ = fs::copy(&target, &ndjson_clone);
                    }
                }
                #[cfg(not(unix))]
                {
                    let _ = fs::copy(&target, &ndjson_clone);
                }
                *disc_clone.lock().unwrap() = Some(target);
                break;
            }
            thread::sleep(Duration::from_millis(300));
        }
    });

    // Launch the wrapped agent command.
    let binary = &agent_cmd[0];
    let rest = &agent_cmd[1..];
    let status = process::Command::new(binary)
        .args(rest)
        .status()
        .with_context(|| format!("failed to launch '{binary}'"))?;

    // Wait for the watcher to finish its current iteration.
    if watcher.join().is_err() {
        eprintln!("sapp-shim: watcher thread panicked");
    }

    // Report.
    {
        let guard = discovered.lock().unwrap();
        if let Some(transcript) = guard.as_ref() {
            println!("sapp-shim: exposed {session} -> {}", transcript.display());
        } else {
            eprintln!("sapp-shim: no transcript discovered within {discover_timeout_secs}s");
        }
    }

    // Clean up the hardlink (mirrors `trap cleanup_files EXIT; rm -f "$ndjson"` in the shell).
    let _ = fs::remove_file(&ndjson);

    // Propagate the agent's exit code.
    let code = status.code().unwrap_or(1);
    if code != 0 {
        process::exit(code);
    }

    Ok(())
}

// ── Pure helpers (ported from sapp-shim.lib.sh) ───────────────────────────────

/// Convert `cwd` to the Claude project directory for that working directory.
///
/// Ports `claude_project_dir`: replaces `/`, `.`, `:`, `\` with `-` to form the slug,
/// then returns `<claude_home>/projects/<slug>`.
pub fn claude_project_dir(cwd: &str, claude_home: &str) -> String {
    let slug: String = cwd
        .chars()
        .map(|c| {
            if matches!(c, '/' | '.' | ':' | '\\') {
                '-'
            } else {
                c
            }
        })
        .collect();
    format!("{claude_home}/projects/{slug}")
}

/// Return the last entry in `after` that is absent from `before`.
///
/// Ports `select_new_transcript`: iterates `after` (caller provides it sorted oldest-first by
/// mtime so the last qualifying entry is the newest) and returns the final non-before candidate.
pub fn select_new_transcript<'a>(before: &[&str], after: &[&'a str]) -> Option<&'a str> {
    let before_set: HashSet<&str> = before.iter().copied().collect();
    let mut newest: Option<&'a str> = None;
    for &candidate in after {
        if !before_set.contains(candidate) {
            newest = Some(candidate);
        }
    }
    newest
}

/// Compute the path where the discovered transcript will be exposed.
///
/// Ports `session_ndjson_path`: `<repo_root>/.run/sessions/<name>.ndjson`.
pub fn session_ndjson_path(repo_root: &Path, name: &str) -> PathBuf {
    repo_root
        .join(".run")
        .join("sessions")
        .join(format!("{name}.ndjson"))
}

/// Return `true` when both paths exist and reside on the same filesystem volume.
///
/// Ports `same_volume` (which uses `stat -c %d` to compare device numbers).
/// Used to decide whether a hardlink is viable (`ln`) or a copy is needed (`cp`).
#[cfg(unix)]
pub fn same_volume(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt as _;
    match (a.metadata(), b.metadata()) {
        (Ok(am), Ok(bm)) => am.dev() == bm.dev(),
        _ => false,
    }
}

// ── Internal helpers ──────────────────────────────────────────────────────────

/// List `*.jsonl` filenames in `dir` sorted by modification time, oldest first.
///
/// Returns an empty vec when the directory does not exist (pre-first-run state).
fn list_jsonl_files(dir: &Path) -> Vec<String> {
    let mut entries: Vec<(std::time::SystemTime, String)> = Vec::new();
    if let Ok(rd) = fs::read_dir(dir) {
        for entry in rd.flatten() {
            let path = entry.path();
            if path.is_file()
                && path.extension().is_some_and(|e| e == "jsonl")
                && let (Ok(meta), Some(name)) = (
                    entry.metadata(),
                    path.file_name().map(|n| n.to_string_lossy().into_owned()),
                )
                && let Ok(mtime) = meta.modified()
            {
                entries.push((mtime, name));
            }
        }
    }
    entries.sort_by_key(|(t, _)| *t);
    entries.into_iter().map(|(_, name)| name).collect()
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::TempDir;

    use super::*;

    // ── claude_project_dir ────────────────────────────────────────────────────

    /// Spec case: "slugs a Linux repo cwd into the Claude project path"
    #[test]
    fn slugs_linux_cwd_into_claude_project_path() {
        assert_eq!(
            claude_project_dir(
                "/home/developer/projects/mimux",
                "/home/developer/.claude"
            ),
            "/home/developer/.claude/projects/-home-developer-self-mimux",
        );
    }

    /// Spec case: "also replaces dots in path segments"
    #[test]
    fn also_replaces_dots_in_path_segments() {
        assert_eq!(
            claude_project_dir("/home/developer/.claude-mem/x", "/home/developer/.claude"),
            "/home/developer/.claude/projects/-home-developer--claude-mem-x",
        );
    }

    // ── select_new_transcript ─────────────────────────────────────────────────

    /// Spec case: "selects the newest transcript not present before launch"
    #[test]
    fn selects_newest_transcript_not_in_before() {
        assert_eq!(
            select_new_transcript(&["a.jsonl"], &["a.jsonl", "b.jsonl"]),
            Some("b.jsonl"),
        );
    }

    /// Spec case: "returns empty output when no transcript is new"
    #[test]
    fn returns_none_when_no_transcript_is_new() {
        assert_eq!(select_new_transcript(&["a.jsonl"], &["a.jsonl"]), None,);
    }

    // ── session_ndjson_path ───────────────────────────────────────────────────

    /// Spec case: "builds the exposed ndjson path"
    #[test]
    fn builds_exposed_ndjson_path() {
        assert_eq!(
            session_ndjson_path(Path::new("/repo"), "self"),
            Path::new("/repo/.run/sessions/self.ndjson"),
        );
    }

    // ── same_volume ───────────────────────────────────────────────────────────

    #[test]
    fn same_volume_true_when_both_on_same_fs() {
        let dir = TempDir::new().unwrap();
        let a = dir.path().join("a");
        let b = dir.path().join("b");
        fs::write(&a, b"").unwrap();
        fs::write(&b, b"").unwrap();
        assert!(same_volume(&a, &b));
    }

    #[test]
    fn same_volume_false_when_target_missing() {
        let dir = TempDir::new().unwrap();
        let a = dir.path().join("a");
        fs::write(&a, b"").unwrap();
        assert!(!same_volume(&a, &dir.path().join("nonexistent")));
    }

    #[test]
    fn same_volume_false_when_both_missing() {
        let dir = TempDir::new().unwrap();
        assert!(!same_volume(&dir.path().join("x"), &dir.path().join("y")));
    }
}
