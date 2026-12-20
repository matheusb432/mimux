#![cfg(target_os = "linux")]

use std::{fs, process::Command};

#[test]
fn core_archive_contains_the_plugin_alias_and_notices_but_no_extra_build_files() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let target = "aarch64-unknown-linux-gnu";
    let binaries = root.join("target").join(target).join("release");
    let notices = root.join("target/licenses").join(target).join("core");
    let plugin = root.join("crates/pwf-nvim/runtime/plugin");
    for dir in [&binaries, &notices, &plugin] {
        fs::create_dir_all(dir).unwrap();
    }
    for binary in [
        "mimux",
        "mimux-server",
        "pwf",
        "pwf-nvim",
        "pwf-mcp",
        "git-tools",
        "scratch",
    ] {
        fs::write(binaries.join(binary), binary).unwrap();
    }
    for notice in ["LICENSE", "THIRD_PARTY_NOTICES", "THIRD_PARTY_LICENSES"] {
        fs::write(notices.join(notice), notice).unwrap();
    }
    fs::write(plugin.join("pwf.lua"), "plugin").unwrap();
    assert_cmd::Command::cargo_bin("xtask")
        .unwrap()
        .args(["package", target])
        .env("XTASK_ROOT_OVERRIDE", root)
        .assert()
        .success();
    let archive = format!(
        "target/packages/mimux-{}-{target}.tar.gz",
        env!("CARGO_PKG_VERSION")
    );
    assert!(
        Command::new("tar")
            .current_dir(root)
            .args(["-xzf", &archive])
            .status()
            .unwrap()
            .success()
    );
    assert_eq!(fs::read_to_string(root.join("gtl")).unwrap(), "git-tools");
    assert!(root.join("pwf-runtime/plugin/pwf.lua").is_file());
    assert!(root.join("THIRD_PARTY_LICENSES").is_file());
    assert!(!root.join("scratch").exists());
}
