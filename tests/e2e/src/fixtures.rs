//! Executable stand-ins for the tools `mimux-serve` shells out to.
//!
//! Both fixtures are real executables placed first on the child's `PATH`, so
//! `mimux-serve` runs its production adapter code against a scripted response
//! instead of a live multiplexer or repository index.

use std::{
    io::Write,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};

/// A scripted multiplexer executable and the `--mux` kind it answers as.
pub struct MultiplexerFixture {
    /// The `--mux` value `mimux-serve` should be started with.
    pub kind: &'static str,
    /// Directory holding the fixture executable, prepended to `PATH`.
    pub directory: tempfile::TempDir,
}

impl MultiplexerFixture {
    /// Builds a `PATH` with the fixture directory ahead of the inherited one.
    #[must_use]
    pub fn path_with_fixture_first(&self) -> std::ffi::OsString {
        let inherited = std::env::var_os("PATH").unwrap_or_default();
        let mut entries = vec![self.directory.path().to_path_buf()];
        entries.extend(std::env::split_paths(&inherited));
        std::env::join_paths(entries).expect("joining PATH entries")
    }
}

/// A `zellij` that reports `live` as its running sessions and, on `attach`,
/// holds the PTY open by exec'ing `cat`.
///
/// `mimux-serve` resolves any name in `live` to a reattach plan and streams the
/// `{"type":"mode","attach":true}` frame, which is the only way to drive a
/// live-session reattach without a real multiplexer on the box.
///
/// # Errors
///
/// Returns an error when the fixture cannot be written or made executable.
pub fn zellij(live: &[&str]) -> Result<MultiplexerFixture> {
    // `list-sessions -n` prints one line per live session with the name first;
    // the parser keeps any line without an `EXITED` marker.
    let lines = live
        .iter()
        .map(|name| format!("  printf '%s\\n' '{name} [Created 1m 0s ago]'"))
        .collect::<Vec<_>>()
        .join("\n");
    let script = format!(
        "#!/bin/sh
case \"$1\" in
list-sessions)
{lines}
  ;;
attach)
  exec cat
  ;;
esac
"
    );
    let directory = tempfile::tempdir().context("creating the zellij fixture directory")?;
    write_executable(&directory.path().join("zellij"), &script)?;
    Ok(MultiplexerFixture {
        kind: "zellij",
        directory,
    })
}

/// One repository row an `loom` fixture reports.
pub struct RepositoryRow {
    /// Absolute path to the repository.
    pub path: PathBuf,
    /// The editor launch code, which may be empty.
    pub code: String,
    /// The short slug `mimux-serve` matches terminal names against.
    pub slug: String,
}

/// A scripted `loom` executable and the directory holding it.
pub struct LoomFixture {
    /// Path to pass as `--loom`.
    pub executable: PathBuf,
    /// Held so the executable outlives the server that resolves it.
    _directory: tempfile::TempDir,
}

/// An `loom` that answers `repos list` with `repositories` and fails otherwise.
///
/// # Errors
///
/// Returns an error when the fixture cannot be written or made executable.
pub fn loom(repositories: &[RepositoryRow]) -> Result<LoomFixture> {
    let manifest = repositories
        .iter()
        .map(|row| format!("{}\t{}\t{}", row.path.display(), row.code, row.slug))
        .collect::<Vec<_>>()
        .join("\n");
    let script = format!(
        "#!/bin/sh
case \"$*\" in
'repos list')
  cat <<'MIMUX_LOOM_REPOSITORIES'
{manifest}
MIMUX_LOOM_REPOSITORIES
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

/// An `loom` that succeeds while reporting no repositories at all, for the
/// empty-source path.
///
/// # Errors
///
/// Returns an error when the fixture cannot be written or made executable.
pub fn loom_without_repositories() -> Result<LoomFixture> {
    let directory = tempfile::tempdir().context("creating the loom fixture directory")?;
    let executable = directory.path().join("loom");
    write_executable(&executable, "#!/bin/sh\nexit 0\n")?;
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
