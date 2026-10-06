#![cfg(test)]

use std::{fs, path::Path};

use assert_cmd::Command;

fn write_styles(root: &Path) {
    let styles = root.join("crates/mimux-browser/src/app/styles");
    fs::create_dir_all(&styles).unwrap();
    fs::write(
        styles.join("app.scss"),
        "@use 'motion';\n@layer base, components;\n@layer components {\n  $gutter: 12px;\n  .fixture { padding: $gutter; padding-inline: $gutter; backdrop-filter: blur(4px); color: #{'color-mix(in oklab, var(--accent) 20%, transparent)'}; &:hover { opacity: .5; } }\n}\n",
    )
    .unwrap();
    fs::write(
        styles.join("_motion.scss"),
        "@keyframes fixture-motion { from { opacity: 0; } to { opacity: 1; } }\n",
    )
    .unwrap();
}

#[test]
fn styles_compiles_imports_layers_and_motion_from_outside_the_workspace() {
    let root = tempfile::tempdir().unwrap();
    let invocation = tempfile::tempdir().unwrap();
    write_styles(root.path());
    let output = root.path().join("target/css/mimux/generated.css");

    Command::cargo_bin("xtask")
        .unwrap()
        .arg("styles")
        .current_dir(invocation.path())
        .env("XTASK_ROOT_OVERRIDE", root.path())
        .env_remove("TRUNK_PROFILE")
        .assert()
        .success();
    let expanded = fs::read_to_string(&output).unwrap();
    assert!(expanded.contains("@keyframes fixture-motion"));
    assert!(expanded.contains("@layer base, components;"));
    assert!(expanded.contains("padding: 12px;"));
    assert!(expanded.contains(".fixture:hover"));
    assert!(expanded.contains("color-mix(in oklab, var(--accent) 20%, transparent)"));

    Command::cargo_bin("xtask")
        .unwrap()
        .arg("styles")
        .current_dir(invocation.path())
        .env("XTASK_ROOT_OVERRIDE", root.path())
        .env("TRUNK_PROFILE", "release")
        .assert()
        .success();
    let compressed = fs::read_to_string(output).unwrap();
    assert!(compressed.len() < expanded.len());
    assert!(compressed.contains("@keyframes fixture-motion"));
    assert!(compressed.contains("@layer base"), "{compressed}");
    assert!(compressed.contains("@layer components"), "{compressed}");
    assert!(compressed.contains("padding:12px"));
    assert!(compressed.contains(".fixture:hover"));
    assert!(compressed.contains("-webkit-backdrop-filter:blur(4px)"));
    assert!(compressed.contains("padding-inline:12px"));
    assert!(
        compressed
            .split_whitespace()
            .collect::<String>()
            .contains("color-mix(inoklab,var(--accent)20%,"),
        "{compressed}"
    );
}

#[test]
fn styles_preserves_unchanged_generated_asset() {
    let root = tempfile::tempdir().unwrap();
    write_styles(root.path());
    let output = root.path().join("target/css/mimux/generated.css");
    let compile = || {
        Command::cargo_bin("xtask")
            .unwrap()
            .arg("styles")
            .env("XTASK_ROOT_OVERRIDE", root.path())
            .env_remove("TRUNK_PROFILE")
            .assert()
            .success();
    };
    compile();
    let previous = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(100);
    fs::File::options()
        .write(true)
        .open(&output)
        .unwrap()
        .set_times(fs::FileTimes::new().set_modified(previous))
        .unwrap();
    compile();
    assert_eq!(fs::metadata(output).unwrap().modified().unwrap(), previous);
}

#[test]
fn styles_reports_compile_errors_and_preserves_the_last_generated_asset() {
    let root = tempfile::tempdir().unwrap();
    write_styles(root.path());
    let output = root.path().join("target/css/mimux/generated.css");
    fs::create_dir_all(output.parent().unwrap()).unwrap();
    fs::write(&output, "previous stylesheet").unwrap();
    fs::write(
        root.path()
            .join("crates/mimux-browser/src/app/styles/_motion.scss"),
        ".broken { color: $undefined; }",
    )
    .unwrap();

    Command::cargo_bin("xtask")
        .unwrap()
        .arg("styles")
        .env("XTASK_ROOT_OVERRIDE", root.path())
        .assert()
        .failure()
        .stderr(predicates::str::contains("compiling"))
        .stderr(predicates::str::contains("Undefined variable"));
    assert_eq!(fs::read_to_string(output).unwrap(), "previous stylesheet");
}
