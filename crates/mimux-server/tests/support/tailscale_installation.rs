//! A server installed in a directory of its own, beside a stand-in for the `mimux` CLI that the
//! server runs for Tailscale access: the stand-in answers `status` with the report in `state`
//! there, turns access on at the origin in `origin` there or off as `enable` and `disable` ask,
//! and logs each call to `calls` there, while `mutation-exit` and `status-exit` there make those
//! calls exit with their code.

use std::{os::unix::fs::PermissionsExt as _, path::Path, process::Command};

/// The origin `enable` turns access on at, unless the installation was made at another.
const STAND_IN_ORIGIN_DEFAULT: &str = "https://fixture.test.ts.net";

const STAND_IN_CLI: &str = r#"#!/bin/sh
directory=$(dirname "$0")
printf '%s\n' "$*" >> "$directory/calls"
if [ "$4" != status ] && [ -f "$directory/mutation-exit" ]; then
  printf '%s\n' 'not installed offline MagicDNS too old' >&2
  exit "$(cat "$directory/mutation-exit")"
fi
case "$4" in
  status)
    cat "$directory/state"
    if [ -f "$directory/status-exit" ]; then exit "$(cat "$directory/status-exit")"; fi
    if grep -q '"state":"disabled"' "$directory/state"; then exit 3; fi
    if grep -q '"state":"conflict"' "$directory/state"; then exit 4; fi
    if grep -q '"state":"unavailable"' "$directory/state"; then exit 5; fi
    ;;
  enable)
    [ "$5" = --json ] || exit 2
    if grep -q '"state":"conflict"' "$directory/state"; then cat "$directory/state"; exit 4; fi
    if grep -q '"state":"unavailable"' "$directory/state"; then cat "$directory/state"; exit 5; fi
    printf '{"schema_version":1,"state":"enabled","url":"%s"}' "$(cat "$directory/origin")" > "$directory/state"
    cat "$directory/state"
    ;;
  disable)
    [ "$5" = --json ] || exit 2
    printf '%s' '{"schema_version":1,"state":"disabled"}' > "$directory/state"
    cat "$directory/state"
    ;;
  *) exit 2 ;;
esac
"#;

pub struct TailscaleInstallation(tempfile::TempDir);

impl TailscaleInstallation {
    /// An installation whose Tailscale access is available and off, and that `enable` turns on at
    /// [`STAND_IN_ORIGIN_DEFAULT`]. It sits beside the test's server binary, which it hard-links,
    /// since the server runs the CLI beside its executable.
    pub fn disabled() -> Self {
        let binary = Path::new(env!("CARGO_BIN_EXE_mimux-dev"));
        let directory = tempfile::tempdir_in(binary.parent().unwrap()).unwrap();
        std::fs::hard_link(binary, directory.path().join("mimux-server")).unwrap();
        let cli = directory.path().join("mimux");
        std::fs::write(&cli, STAND_IN_CLI).unwrap();
        std::fs::set_permissions(cli, std::fs::Permissions::from_mode(0o700)).unwrap();
        let installation = Self(directory);
        installation.serve_at(STAND_IN_ORIGIN_DEFAULT);
        installation.report(r#"{"schema_version":1,"state":"disabled"}"#);
        installation
    }

    /// An installation whose Tailscale access is on at `origin`, such as
    /// `https://box.example.ts.net`, and that `enable` turns on there again.
    pub fn enabled_at(origin: &str) -> Self {
        let installation = Self::disabled();
        installation.serve_at(origin);
        installation.report(
            &serde_json::json!({"schema_version": 1, "state": "enabled", "url": origin})
                .to_string(),
        );
        installation
    }

    fn serve_at(&self, origin: &str) {
        std::fs::write(self.path().join("origin"), origin).unwrap();
    }

    /// Has the stand-in answer `status` with `report`.
    pub fn report(&self, report: &str) {
        std::fs::write(self.path().join("state"), report).unwrap();
    }

    pub fn path(&self) -> &Path {
        self.0.path()
    }

    /// How many times the server has had the stand-in answer `status`.
    pub fn status_reads(&self) -> usize {
        let calls = match std::fs::read_to_string(self.path().join("calls")) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return 0,
            calls => calls.unwrap(),
        };
        calls
            .lines()
            .filter(|call| call.split_whitespace().nth(3) == Some("status"))
            .count()
    }

    /// The installed server, prepared as [`super::isolated_command`] prepares the test's own.
    pub fn server_command(&self, root: &Path, executables: &[&Path]) -> Command {
        super::isolated_command(&self.path().join("mimux-server"), root, executables)
    }
}
