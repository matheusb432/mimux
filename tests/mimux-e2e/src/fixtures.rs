//! Executable stand-ins for the tools `mimux-server` shells out to.
//!
//! Both fixtures are real executables placed first on the child's `PATH`, so
//! `mimux-server` runs its production adapter code against a scripted response
//! instead of a live multiplexer or project index.

use std::{
    io::Write,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};

/// A scripted multiplexer executable and the `--mux` kind it answers as.
pub struct MultiplexerFixture {
    /// The `--mux` value `mimux-server` should be started with.
    pub kind: &'static str,
    /// Directory holding the fixture executable, prepended to `PATH`.
    pub directory: tempfile::TempDir,
}

impl MultiplexerFixture {
    /// Builds a `PATH` with the fixture directory ahead of the inherited one.
    ///
    /// # Errors
    ///
    /// Returns an error when the resulting paths cannot be joined.
    pub fn path_with_fixture_first(&self) -> Result<std::ffi::OsString> {
        let inherited = std::env::var_os("PATH").unwrap_or_default();
        let mut entries = vec![self.directory.path().to_path_buf()];
        entries.extend(std::env::split_paths(&inherited));
        std::env::join_paths(entries).context("joining fixture and inherited PATH entries")
    }
}

/// A `tmux` that reports `live` as its running sessions, answers exact presence checks, and on
/// attach holds the PTY open by exec'ing `cat`.
///
/// # Errors
///
/// Returns an error when the fixture cannot be written or made executable.
pub fn tmux(live: &[&str]) -> Result<MultiplexerFixture> {
    // `list-sessions -F` prints one session name per line.
    let lines = live
        .iter()
        .map(|name| format!("  printf '%s\\n' '{name}'"))
        .collect::<Vec<_>>()
        .join("\n");
    let exact_targets = live
        .iter()
        .map(|name| format!("  '={name}') exit 0 ;;"))
        .collect::<Vec<_>>()
        .join("\n");
    let script = format!(
        "#!/bin/sh
case \"$1\" in
list-sessions)
{lines}
  ;;
has-session)
  case \"$3\" in
{exact_targets}
  *) exit 1 ;;
  esac
  ;;
attach-session)
  exec cat
  ;;
esac
"
    );
    let directory = tempfile::tempdir().context("creating the tmux fixture directory")?;
    write_executable(&directory.path().join("tmux"), &script)?;
    Ok(MultiplexerFixture {
        kind: "tmux",
        directory,
    })
}

/// One project record an `loom` fixture reports.
pub struct ProjectRow {
    /// Canonical home-relative Loom project source.
    pub source: String,
    /// Stable Loom project ID.
    pub id: String,
    /// Human-readable Loom project title.
    pub title: String,
    /// Canonical Loom multiplexer session name.
    pub mux_session_name: String,
}

/// A scripted `loom` executable and the directory holding it.
pub struct LoomFixture {
    /// Path to pass as `--loom`.
    pub executable: PathBuf,
    /// Held so the executable outlives the server that resolves it.
    _directory: tempfile::TempDir,
}

/// An `loom` that answers `project list --json` with `projects` and fails otherwise.
///
/// # Errors
///
/// Returns an error when the fixture cannot be written or made executable.
pub fn loom(projects: &[ProjectRow]) -> Result<LoomFixture> {
    let manifest = projects
        .iter()
        .map(|row| {
            serde_json::json!({
                "id": row.id,
                "title": row.title,
                "mux_session_name": row.mux_session_name,
                "source": {"kind": "directory", "value": row.source},
                "git_remote": null,
                "is_paused": false,
                "affiliation": "personal",
                "color": null,
                "groups": []
            })
        })
        .collect::<Vec<_>>();
    let manifest = serde_json::to_string(&manifest).context("serializing Loom fixture projects")?;
    let script = format!(
        "#!/bin/sh
case \"$*\" in
'project list --json')
  cat <<'MIMUX_LOOM_PROJECTS'
{manifest}
MIMUX_LOOM_PROJECTS
  ;;
*)
  exit 1
  ;;
esac
"
    );
    let directory = tempfile::tempdir().context("creating the loom fixture directory")?;
    let executable = directory.path().join("loom");
    write_executable(&executable, &script)?;
    Ok(LoomFixture {
        executable,
        _directory: directory,
    })
}

fn write_executable(path: &Path, script: &str) -> Result<()> {
    let mut file = std::fs::File::create(path)
        .with_context(|| format!("creating fixture {}", path.display()))?;
    file.write_all(script.as_bytes())
        .with_context(|| format!("writing fixture {}", path.display()))?;
    drop(file);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
            .with_context(|| format!("marking fixture {} executable", path.display()))?;
    }
    Ok(())
}
