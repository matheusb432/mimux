#![cfg(test)]

use assert_cmd::Command;

fn generate_lockfile(root: &std::path::Path) {
    let status = std::process::Command::new("cargo")
        .args(["generate-lockfile", "--offline"])
        .current_dir(root)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(status.success());
}

struct WorkspacePackageFixture<'fixture> {
    directory: &'fixture str,
    name: &'fixture str,
    manifest_extra: &'fixture str,
}

fn write_workspace_fixture(root: &std::path::Path, packages: &[WorkspacePackageFixture<'_>]) {
    let members = packages
        .iter()
        .map(|package| format!("\"{}\"", package.directory))
        .collect::<Vec<_>>()
        .join(", ");
    std::fs::write(
        root.join("Cargo.toml"),
        format!("[workspace]\nresolver = \"3\"\nmembers = [{members}]\n"),
    )
    .unwrap();

    for package in packages {
        let directory = root.join(package.directory);
        std::fs::create_dir_all(directory.join("src")).unwrap();
        std::fs::write(directory.join("src/lib.rs"), "").unwrap();
        std::fs::write(
            directory.join("Cargo.toml"),
            format!(
                "[package]\nname = \"{}\"\nversion = \"0.0.0\"\nedition = \"2024\"\n{}",
                package.name, package.manifest_extra
            ),
        )
        .unwrap();
    }

    generate_lockfile(root);
}

#[test]
fn check_structure_accepts_allowed_flat_package_graph() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    write_workspace_fixture(
        root,
        &[
            WorkspacePackageFixture {
                directory: "crates/mimux-models",
                name: "mimux-models",
                manifest_extra: "",
            },
            WorkspacePackageFixture {
                directory: "crates/mimux-application",
                name: "mimux-application",
                manifest_extra: "\n[dependencies]\nmimux-models = { path = \"../mimux-models\" }\n",
            },
        ],
    );

    Command::cargo_bin("xtask")
        .unwrap()
        .arg("check-structure")
        .env("XTASK_ROOT_OVERRIDE", root)
        .assert()
        .success()
        .stdout(predicates::str::contains("OK: architecture gate passed"));
}

#[test]
fn check_structure_reports_forbidden_edge_and_exits_3() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    write_workspace_fixture(
        root,
        &[
            WorkspacePackageFixture {
                directory: "crates/mimux-server",
                name: "mimux-server",
                manifest_extra: "\n[dev-dependencies]\nmimux-browser = { path = \"../mimux-browser\" }\n",
            },
            WorkspacePackageFixture {
                directory: "crates/mimux-browser",
                name: "mimux-browser",
                manifest_extra: "",
            },
        ],
    );

    Command::cargo_bin("xtask")
        .unwrap()
        .arg("check-structure")
        .env("XTASK_ROOT_OVERRIDE", root)
        .assert()
        .code(3)
        .stderr(predicates::str::contains("crates/mimux-server"))
        .stderr(predicates::str::contains("crates/mimux-browser"))
        .stderr(predicates::str::contains("development"))
        .stderr(predicates::str::contains(
            "server may not depend on frontend crates",
        ));
}

#[test]
fn check_structure_rejects_unclassified_workspace_member() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    write_workspace_fixture(
        root,
        &[WorkspacePackageFixture {
            directory: "misc/tool",
            name: "fixture-unclassified",
            manifest_extra: "",
        }],
    );

    Command::cargo_bin("xtask")
        .unwrap()
        .arg("check-structure")
        .env("XTASK_ROOT_OVERRIDE", root)
        .assert()
        .code(3)
        .stderr(predicates::str::contains("fixture-unclassified"))
        .stderr(predicates::str::contains("misc/tool"))
        .stderr(predicates::str::contains(
            "workspace packages must have an architecture role",
        ));
}

#[test]
fn ship_missing_commands_reports_bootstrap_recovery() {
    let dir = tempfile::TempDir::new().unwrap();

    Command::cargo_bin("xtask")
        .unwrap()
        .args(["ship", "--force"])
        .env("PATH", "")
        .env("XTASK_ROOT_OVERRIDE", dir.path())
        .assert()
        .failure()
        .stderr(predicates::str::contains(
            "required commands are missing: cargo, trunk, tmux",
        ))
        .stderr(predicates::str::contains("just bootstrap"))
        .stderr(predicates::str::contains("just ship"));
}

#[test]
fn database_setup_without_sqlx_on_path_names_the_pinned_version() {
    let dir = tempfile::TempDir::new().unwrap();
    for catalog in ["migrations", "migrations_git", "migrations_tasks"] {
        let migrations = dir.path().join("crates/mimux-migrator").join(catalog);
        std::fs::create_dir_all(&migrations).unwrap();
        std::fs::write(migrations.join("0001_initial_schema.sql"), "SELECT 1;\n").unwrap();
    }

    Command::cargo_bin("xtask")
        .unwrap()
        .arg("database-setup")
        .env("PATH", "")
        .env("XTASK_ROOT_OVERRIDE", dir.path())
        .assert()
        .failure()
        .stderr(predicates::str::contains("sqlx-cli 0.9.0 must be on PATH"));
}

/// A checkout whose `cargo`, `trunk`, and `sqlx` only log their arguments, returning the `PATH`
/// that finds them.
#[cfg(unix)]
fn fake_build_tools(dir: &std::path::Path) -> String {
    use std::{fs, os::unix::fs::PermissionsExt as _};

    let bin = dir.join("bin");
    fs::create_dir_all(&bin).unwrap();
    fs::create_dir_all(dir.join("crates/mimux-server/browser-dist")).unwrap();
    for catalog in ["migrations", "migrations_git", "migrations_tasks"] {
        let migrations = dir.join("crates/mimux-migrator").join(catalog);
        fs::create_dir_all(&migrations).unwrap();
        fs::write(migrations.join("0001_initial_schema.sql"), "SELECT 1;\n").unwrap();
    }
    let sqlx = bin.join("sqlx");
    fs::write(
        &sqlx,
        "#!/bin/sh\n[ \"$1\" = \"--version\" ] && printf 'sqlx-cli-sqlx 0.9.0\\n'\nexit 0\n",
    )
    .unwrap();
    fs::set_permissions(&sqlx, fs::Permissions::from_mode(0o755)).unwrap();

    for executable in [&bin.join("cargo"), &bin.join("trunk")] {
        fs::write(
            executable,
            "#!/bin/sh\nprintf '%s %s\\n' \"$(basename \"$0\")\" \"$*\" >> \"$MIMUX_AUTOMATION_TEST_LOG\"\n",
        )
        .unwrap();
        fs::set_permissions(executable, fs::Permissions::from_mode(0o755)).unwrap();
    }
    format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    )
}

#[cfg(unix)]
#[test]
fn build_release_precompresses_text_and_preserves_identical_assets() {
    use std::fs;

    let dir = tempfile::TempDir::new().unwrap();
    let log = dir.path().join("sequence.log");
    let path = fake_build_tools(dir.path());
    let staged = dir.path().join("target/client-dist");
    let embedded = dir.path().join("crates/mimux-server/browser-dist");
    fs::create_dir_all(staged.join("assets")).unwrap();
    fs::write(staged.join("index.html"), "new index").unwrap();
    fs::write(staged.join("assets/unchanged.css"), "same css").unwrap();
    fs::write(staged.join("assets/unchanged.woff2"), "same font").unwrap();
    fs::create_dir_all(embedded.join("assets")).unwrap();
    fs::create_dir_all(embedded.join("obsolete")).unwrap();
    fs::write(embedded.join("index.html"), "old index").unwrap();
    fs::write(
        embedded.join("assets/unchanged.css.zst"),
        zstd::encode_all(&b"same css"[..], 3).unwrap(),
    )
    .unwrap();
    fs::write(embedded.join("assets/unchanged.css.br"), "kept brotli").unwrap();
    fs::write(embedded.join("assets/unchanged.woff2"), "same font").unwrap();
    fs::write(embedded.join("obsolete/old.js"), "old asset").unwrap();
    // The previous build encoded at release effort, so its current encodings stay.
    let effort_record = dir.path().join("target/client-dist-encoding-effort");
    fs::write(&effort_record, "release").unwrap();
    let unchanged = [
        embedded.join("assets/unchanged.css.zst"),
        embedded.join("assets/unchanged.css.br"),
        embedded.join("assets/unchanged.woff2"),
    ];
    let previous = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(100);
    for path in &unchanged {
        fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_times(fs::FileTimes::new().set_modified(previous))
            .unwrap();
    }

    Command::cargo_bin("xtask")
        .unwrap()
        .args(["build", "--release"])
        .env("PATH", &path)
        .env("XTASK_ROOT_OVERRIDE", dir.path())
        .env("MIMUX_AUTOMATION_TEST_LOG", &log)
        .assert()
        .success();

    assert_eq!(
        fs::read_to_string(&log).unwrap(),
        format!(
            "trunk --config crates/mimux-browser/Trunk.toml build --release --dist {}\ncargo build --release -p mimux\n",
            staged.display()
        )
    );
    assert!(!embedded.join("index.html").exists());
    assert_eq!(
        zstd::decode_all(&fs::read(embedded.join("index.html.zst")).unwrap()[..]).unwrap(),
        b"new index"
    );
    assert!(embedded.join("index.html.br").is_file());
    for path in &unchanged {
        assert_eq!(
            fs::metadata(path).unwrap().modified().unwrap(),
            previous,
            "{}",
            path.display()
        );
    }
    assert!(!embedded.join("obsolete").exists());
    assert!(
        dir.path()
            .join("crates/mimux-server/browser-dist/.gitkeep")
            .is_file()
    );

    // A development build must not keep encodings another effort produced.
    Command::cargo_bin("xtask")
        .unwrap()
        .args(["build"])
        .env("PATH", &path)
        .env("XTASK_ROOT_OVERRIDE", dir.path())
        .env("MIMUX_AUTOMATION_TEST_LOG", &log)
        .assert()
        .success();
    assert_ne!(
        fs::read(embedded.join("assets/unchanged.css.br")).unwrap(),
        b"kept brotli"
    );
    assert_eq!(fs::read_to_string(&effort_record).unwrap(), "development");
    assert!(
        !dir.path().join(".artifacts").exists(),
        "task_land moves a worktree's .artifacts into the main checkout"
    );
}

#[test]
fn check_setup_names_what_a_fresh_checkout_lacks_until_setup_prepared_it() {
    let dir = tempfile::TempDir::new().unwrap();
    let check_setup = || {
        Command::cargo_bin("xtask")
            .unwrap()
            .arg("check-setup")
            .env("XTASK_ROOT_OVERRIDE", dir.path())
            .assert()
    };
    check_setup().failure().stderr(predicates::str::contains(
        "this checkout lacks the development database and the built client; run `just setup`",
    ));

    let database = dir.path().join(".run/dev-state/data/mimux/mimux.db");
    std::fs::create_dir_all(database.parent().unwrap()).unwrap();
    std::fs::write(&database, "").unwrap();
    check_setup()
        .failure()
        .stderr(predicates::str::contains("lacks the built client;"));

    let client = dir.path().join("crates/mimux-server/browser-dist");
    std::fs::create_dir_all(&client).unwrap();
    std::fs::write(client.join("index.html.zst"), "").unwrap();
    check_setup().success();
}
