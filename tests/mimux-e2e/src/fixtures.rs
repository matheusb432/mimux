//! Local stand-ins for the tools used by `mimux-server`.
//!
//! The multiplexer fixture is an executable placed first on the child's `PATH`.

use std::{io::Write, path::Path};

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

/// A stateful `tmux` that reports `live`, creates detached sessions, answers exact presence
/// checks, and on attach holds the PTY open by exec'ing `cat`.
///
/// # Errors
///
/// Returns an error when the fixture cannot be written or made executable.
pub fn tmux(live: &[&str]) -> Result<MultiplexerFixture> {
    let script = "#!/bin/sh
[ \"$1\" = \"-N\" ] && shift
sessions=$(dirname \"$0\")/sessions
case \"$1\" in
list-sessions)
  while IFS= read -r name; do
    [ -n \"$name\" ] && printf '%s:0\\n' \"$name\"
  done < \"$sessions\"
  ;;
has-session)
  target=${3#=}
  grep -Fqx \"$target\" \"$sessions\"
  ;;
new-session)
  [ -n \"${MIMUX_TEST_TMUX_USER_SCOPE:-}\" ] || exit 65
  [ \"$2\" = \"-d\" ] && [ \"$3\" = \"-s\" ] && [ \"$5\" = \"-c\" ] || exit 64
  [ -d \"$6\" ] || exit 1
  grep -Fqx \"$4\" \"$sessions\" && exit 1
  printf '%s\\n' \"$4\" >> \"$sessions\"
  ;;
attach-session)
  target=${3#=}
  grep -Fqx \"$target\" \"$sessions\" || exit 1
  exec cat
  ;;
*)
  exit 64
  ;;
esac
";
    let systemd_run = "#!/bin/sh
while [ \"$#\" -gt 0 ]; do
  if [ \"$1\" = \"--\" ]; then
    shift
    export MIMUX_TEST_TMUX_USER_SCOPE=1
    exec \"$@\"
  fi
  shift
done
exit 64
";
    let directory = tempfile::tempdir().context("creating the tmux fixture directory")?;
    let mut sessions = live.join("\n");
    if !sessions.is_empty() {
        sessions.push('\n');
    }
    std::fs::write(directory.path().join("sessions"), sessions)
        .context("writing the tmux fixture session state")?;
    write_executable(&directory.path().join("tmux"), script)?;
    write_executable(&directory.path().join("systemd-run"), systemd_run)?;
    Ok(MultiplexerFixture {
        kind: "tmux",
        directory,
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
