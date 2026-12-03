#![cfg(unix)]
#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

//! `xtask android computers` against a stand-in `adb` and a stand-in server: the device's list
//! goes to the server and the server's list goes back to the app's files.

use std::{os::unix::fs::PermissionsExt as _, path::Path};

use assert_cmd::Command;

const DEVICE_LIST: &str = "/sdcard/Android/data/com.mimux.android/files/computers.toml";

/// Logs each call; holds the device's list in `TEST_DEVICE_LIST`, which `pull` reads and `push`
/// replaces.
const FAKE_ADB: &str = r#"#!/bin/sh
[ "$1" = -s ] && shift 2
printf '%s\n' "$*" >> "$TEST_ADB_LOG"
case "$1" in
  shell) [ "$2" = test ] && { [ -e "$TEST_DEVICE_LIST" ]; exit $?; }; exit 0 ;;
  pull) cp "$TEST_DEVICE_LIST" "$3" ;;
  push) cp "$2" "$TEST_DEVICE_LIST" ;;
esac
"#;

/// Writes the list it was given as `--present`, after a line of its own, as its new list.
const FAKE_SERVER: &str = r#"#!/bin/sh
[ "$1" = phone-computers ] || exit 2
shift
output=
present=
while [ "$#" -gt 0 ]; do
  case "$1" in
    --output) output=$2; shift 2 ;;
    --present) present=$2; shift 2 ;;
    *) exit 2 ;;
  esac
done
{ echo '# from the stand-in server'; [ -n "$present" ] && cat "$present"; } > "$output"
echo 'computers on the list: notebook'
"#;

const PRESENT: &str = "[[computers]]\nname = \"notebook\"\nkind = \"laptop\"\n";

fn write_executable(path: &Path, content: &str) {
    std::fs::write(path, content).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn the_devices_list_reaches_the_server_and_its_list_reaches_the_apps_files() {
    let directory = tempfile::tempdir().unwrap();
    let executables = directory.path().join("bin");
    std::fs::create_dir_all(&executables).unwrap();
    write_executable(&executables.join("adb"), FAKE_ADB);
    let server = directory.path().join("mimux-server");
    write_executable(&server, FAKE_SERVER);
    let device_list = directory.path().join("device-computers.toml");
    std::fs::write(&device_list, PRESENT).unwrap();
    let adb_log = directory.path().join("adb.log");
    let path = format!(
        "{}:{}",
        executables.display(),
        std::env::var("PATH").unwrap_or_default()
    );

    let assert = Command::cargo_bin("xtask")
        .unwrap()
        .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap())
        .args(["android", "computers", "emulator-5554"])
        .env("PATH", path)
        .env("MIMUX_SERVER_EXE", &server)
        .env("TEST_ADB_LOG", &adb_log)
        .env("TEST_DEVICE_LIST", &device_list)
        .assert()
        .success();

    let stdout = String::from_utf8_lossy(&assert.get_output().stdout).into_owned();
    assert!(
        stdout.contains("Android app: emulator-5554: computers on the list: notebook"),
        "{stdout}"
    );
    let written = std::fs::read_to_string(&device_list).unwrap();
    assert_eq!(written, format!("# from the stand-in server\n{PRESENT}"));
    let log = std::fs::read_to_string(&adb_log).unwrap();
    assert!(
        log.lines()
            .any(|line| line.starts_with("push ") && line.ends_with(&format!(" {DEVICE_LIST}"))),
        "{log}"
    );
}
