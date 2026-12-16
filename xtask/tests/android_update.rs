#![cfg(unix)]
#![allow(clippy::unwrap_used, reason = "test fixtures")]

use std::{fs, os::unix::fs::PermissionsExt as _, path::Path, time::Duration};

use assert_cmd::Command;

fn executable(path: &Path, script: &str) {
    fs::write(path, format!("#!/bin/sh\nset -eu\n{script}\n")).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn without_adb_the_update_builds_above_the_server_and_republishes_both_cached_arm_apks() {
    let directory = tempfile::tempdir().unwrap();
    let home = directory.path();
    let bin = home.join("bin");
    let server = bin.join("mimux-server");
    let releases = home.join("data/mimux/android-app");
    let output = home.join("crates/mimux-android/android/app/build/outputs/apk/release");
    for path in [&bin, &releases, &output] {
        fs::create_dir_all(path).unwrap();
    }
    executable(
        &bin.join("cargo"),
        r#"[ "$1" = metadata ]
echo '{"packages":[{"name":"mimux-android","version":"0.1.0","id":"app","dependencies":[],"targets":[],"features":{},"manifest_path":"/app/Cargo.toml"}],"workspace_members":["app"],"resolve":{"nodes":[{"id":"app","dependencies":[]}]},"workspace_root":"/","target_directory":"/target","version":1}'"#,
    );
    executable(
        &bin.join("git"),
        r#"case "$1" in
  ls-files) ;;
  hash-object) echo 123456789abc ;;
  *) exit 2 ;;
esac"#,
    );
    executable(
        &bin.join("just"),
        r#"case "$2" in
  _require-toolchain) ;;
  _application-id) echo com.example.app ;;
  _build)
    [ "$4" = armeabi-v7a ]
    [ "$5" = arm64-v8a ]
    echo "$3" > "$OUTPUT/app.apk"
    echo "$3" > "$OUTPUT/app64.apk"
    printf '{"elements":[{"filters":[{"filterType":"ABI","value":"armeabi-v7a"}],"versionCode":%s,"versionName":"0.1.0+123456789abc","outputFile":"app.apk"},{"filters":[{"filterType":"ABI","value":"arm64-v8a"}],"versionCode":%s,"versionName":"0.1.0+123456789abc","outputFile":"app64.apk"}]}' "$3" "$3" > "$OUTPUT/output-metadata.json" ;;
  *) exit 2 ;;
esac"#,
    );
    executable(
        &server,
        r#"[ "$1 $2" = "android-app publish" ]
[ "$7" = --apk ]
[ "$8" = "arm64-v8a=$OUTPUT/app64.apk" ]
[ "$9" = --apk ]
[ "${10}" = "armeabi-v7a=$OUTPUT/app.apk" ]
read -r code < "$OUTPUT/app.apk"
[ "$code" = "$6" ]
printf '{"version_code":%s,"version_name":"%s","apks":[{"abi":"armeabi-v7a","size":11},{"abi":"arm64-v8a","size":11}]}\n' "$6" "$4" > "$RELEASES/release.json"
echo "$6" >> "$HOME/published""#,
    );
    fs::write(
        releases.join("release.json"),
        r#"{"version_code":2099999999,"version_name":"0.1.0+000000000000","apks":[{"abi":"armeabi-v7a","size":11}]}"#,
    )
    .unwrap();

    for _ in 0..2 {
        Command::cargo_bin("xtask")
            .unwrap()
            .args(["android", "update"])
            .current_dir(home)
            .env_clear()
            .env("HOME", home)
            .env("XDG_DATA_HOME", home.join("data"))
            .env("XTASK_ROOT_OVERRIDE", home)
            .env("PATH", &bin)
            .env("MIMUX_SERVER_EXE", &server)
            .env("OUTPUT", &output)
            .env("RELEASES", &releases)
            .timeout(Duration::from_secs(30))
            .assert()
            .success();
    }
    assert_eq!(
        fs::read_to_string(home.join("published")).unwrap(),
        "2100000000\n2100000000\n"
    );
}
