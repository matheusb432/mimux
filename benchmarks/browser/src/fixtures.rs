//! Local stand-ins for the tools used by `mimux-server`.
//!
//! Executable fixtures are placed first on the child server's `PATH`.

use std::{io::Write, path::Path};

use anyhow::{Context, Result};

/// A scripted multiplexer executable and the `--mux` kind it answers as.
pub struct MultiplexerFixture {
    /// The `--mux` value `mimux-server` should be started with.
    pub kind: &'static str,
    /// Directory holding the fixture executable, prepended to `PATH`.
    pub directory: tempfile::TempDir,
}

/// An isolated user-service registration and a fake `systemctl` executable.
pub(crate) struct AutostartFixture {
    _root: tempfile::TempDir,
    config_home: std::path::PathBuf,
    executable_directory: std::path::PathBuf,
}

impl AutostartFixture {
    pub(crate) fn config_home(&self) -> &Path {
        &self.config_home
    }

    pub(crate) fn executable_directory(&self) -> &Path {
        &self.executable_directory
    }
}

/// Isolates native-service registration for benchmark servers.
///
/// The pre-existing unit makes the real autostart adapter exercise its replace
/// path. The fake executable accepts only the expected user-systemd operations.
pub(crate) fn autostart() -> Result<AutostartFixture> {
    let root = tempfile::tempdir().context("creating the autostart fixture directory")?;
    let config_home = root.path().join("config");
    let service_directory = config_home.join("systemd/user");
    let executable_directory = root.path().join("bin");
    std::fs::create_dir_all(&service_directory)
        .context("creating the autostart fixture service directory")?;
    std::fs::create_dir_all(&executable_directory)
        .context("creating the autostart fixture executable directory")?;
    std::fs::write(
        service_directory.join("mimux.service"),
        "[Unit]\nDescription=Mimux benchmark placeholder\n",
    )
    .context("writing the autostart fixture service")?;

    let systemctl = r#"#!/bin/sh
[ "$1" = "--user" ] || exit 64
case "$2" in
status)
  [ "$#" -eq 3 ] && [ "$3" = "mimux" ] || exit 64
  exit 3
  ;;
disable|enable)
  [ "$#" -eq 3 ] || exit 64
  [ "$3" = "$XDG_CONFIG_HOME/systemd/user/mimux.service" ] || exit 64
  ;;
daemon-reload)
  [ "$#" -eq 2 ] || exit 64
  ;;
*)
  exit 64
  ;;
esac
"#;
    write_executable(&executable_directory.join("systemctl"), systemctl)?;
    write_executable(
        &executable_directory.join("tailscale"),
        "#!/bin/sh\nprintf 'Tailscale is unavailable in this fixture\\n' >&2\nexit 1\n",
    )?;
    Ok(AutostartFixture {
        _root: root,
        config_home,
        executable_directory,
    })
}

pub(crate) fn path_with_fixtures_first(directories: &[&Path]) -> Result<std::ffi::OsString> {
    let inherited = std::env::var_os("PATH").unwrap_or_default();
    let mut entries = directories
        .iter()
        .map(|directory| (*directory).to_path_buf())
        .collect::<Vec<_>>();
    entries.extend(std::env::split_paths(&inherited));
    std::env::join_paths(entries).context("joining fixture and inherited PATH entries")
}

/// A stateful `tmux` that reports `live`, creates detached sessions, answers exact presence
/// checks, and on attach holds the PTY open by exec'ing `cat`.
///
/// # Errors
///
/// Returns an error when the fixture cannot be written or made executable.
pub fn tmux(live: &[&str]) -> Result<MultiplexerFixture> {
    let script = r#"#!/bin/sh
[ "$1" = "-N" ] && shift
[ "$1" = "-T" ] && [ "$2" = "sync" ] && shift 2
[ "$1" = "-u" ] && shift
if [ "$1" = "set-option" ]; then
  [ "$2" = "-w" ] && [ "$3" = "-t" ] && [ "$5" = "window-size" ] && [ "$6" = "smallest" ] && [ "$7" = ";" ] || exit 64
  shift 7
fi
root=$(dirname "$0")
sessions=$root/sessions
case "$1" in
-C)
  shift
  [ "$1" = "attach-session" ] && [ "$2" = "-r" ] && [ "$3" = "-f" ] && [ "$5" = "-t" ] || exit 64
  target=${6#=}
  grep -Fqx "$target" "$sessions" || exit 1
  touch "$root/output-$target"
  read -r command
  printf 'mimux-output-observer-ready\n%%end 1 1 0\n'
  exec tail -n 0 -f "$root/output-$target"
  ;;
list-sessions)
  while IFS= read -r name; do
    [ -n "$name" ] && printf '%s:0\n' "$name"
  done < "$sessions"
  ;;
list-panes)
  [ -f "$root/activity-failed" ] && exit 2
  pane=0
  while IFS= read -r name; do
    [ -n "$name" ] && printf '%%%s\t%s\t1\tzsh\t\n' "$pane" "$name" && pane=$((pane + 1))
  done < "$sessions"
  ;;
has-session)
  target=${3#=}
  grep -Fqx "$target" "$sessions"
  ;;
kill-session)
  [ "$#" -eq 3 ] && [ "$2" = "-t" ] || exit 64
  target=${3#=}
  grep -Fqx "$target" "$sessions" || exit 1
  grep -Fvx "$target" "$sessions" > "$sessions.next"
  mv "$sessions.next" "$sessions"
  ;;
new-session)
  [ -n "${MIMUX_TEST_TMUX_USER_SCOPE:-}" ] || exit 65
  [ "$2" = "-d" ] && [ "$3" = "-s" ] && [ "$5" = "-c" ] || exit 64
  [ -d "$6" ] || exit 1
  grep -Fqx "$4" "$sessions" && exit 1
  printf '%s\n' "$4" >> "$sessions"
  ;;
attach-session)
  shift
  if [ "$1" = "-f" ]; then
    [ "$2" = "ignore-size" ] || exit 64
    shift 2
  fi
  [ "$#" -eq 2 ] && [ "$1" = "-t" ] || exit 64
  target=${2#=}
  grep -Fqx "$target" "$sessions" || exit 1
  exec cat
  ;;
refresh-client)
  [ "$#" -eq 5 ] && [ "$2" = "-t" ] && [ "$4" = "-f" ] || exit 64
  case "$5" in ignore-size|'!ignore-size') exit 0 ;; *) exit 64 ;; esac
  ;;
*)
  exit 64
  ;;
esac
"#;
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
