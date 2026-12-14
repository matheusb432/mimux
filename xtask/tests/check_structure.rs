//! The architecture gate run against a workspace of its own, whose packages take the names the
//! gate classifies.
#![cfg(test)]

use std::{fmt::Write as _, fs, path::Path};

use assert_cmd::Command;

/// Writes an empty library package `name` under `root` that depends on `dependencies` by path.
fn package(root: &Path, name: &str, dependencies: &[(&str, &str)]) {
    let directory = root.join(name);
    fs::create_dir_all(directory.join("src")).unwrap();
    fs::write(directory.join("src/lib.rs"), "").unwrap();
    let dependencies =
        dependencies
            .iter()
            .fold(String::new(), |mut manifest, (dependency, path)| {
                writeln!(manifest, "{dependency} = {{ path = \"{path}\" }}").unwrap();
                manifest
            });
    fs::write(
        directory.join("Cargo.toml"),
        format!(
            "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\n{dependencies}"
        ),
    )
    .unwrap();
}

#[test]
fn modules_meet_only_through_process_roots_and_inner_layers_stay_framework_free() {
    let directory = tempfile::tempdir().unwrap();
    let workspace = directory.path().join("workspace");
    let crates = workspace.join("crates");
    // Outside the workspace directory, so the gate sees it as an external crate.
    package(directory.path(), "sqlx", &[]);
    package(&crates, "gtl-stage-trace", &[]);
    package(&crates, "mimux-local-transport", &[]);
    package(&crates, "mimux-codex-locks", &[]);
    for consumer in ["mimux-infra", "pwf-mcp"] {
        package(
            &crates,
            consumer,
            &[("mimux-codex-locks", "../mimux-codex-locks")],
        );
    }
    package(
        &crates,
        "mimux-models",
        &[
            ("gtl-stage-trace", "../gtl-stage-trace"),
            ("sqlx", "../../../sqlx"),
        ],
    );
    package(&crates, "gtl-models", &[]);
    package(
        &crates,
        "gtl-application",
        &[
            ("gtl-models", "../gtl-models"),
            ("mimux-models", "../mimux-models"),
        ],
    );
    package(
        &crates,
        "gtl-server",
        &[
            ("gtl-application", "../gtl-application"),
            ("mimux-local-transport", "../mimux-local-transport"),
        ],
    );
    package(
        &crates,
        "gtl-client",
        &[("mimux-local-transport", "../mimux-local-transport")],
    );
    package(
        &crates,
        "gtl-cli",
        &[
            ("gtl-client", "../gtl-client"),
            ("gtl-server", "../gtl-server"),
        ],
    );
    package(
        &crates,
        "mimux-server",
        &[
            ("gtl-server", "../gtl-server"),
            ("mimux-local-transport", "../mimux-local-transport"),
            ("mimux-models", "../mimux-models"),
        ],
    );
    fs::write(
        workspace.join("Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/*\"]\n",
    )
    .unwrap();
    Command::new(env!("CARGO"))
        .args(["generate-lockfile", "--offline"])
        .current_dir(&workspace)
        .assert()
        .success();

    let output = Command::cargo_bin("xtask")
        .unwrap()
        .arg("check-structure")
        .env("XTASK_ROOT_OVERRIDE", &workspace)
        .assert()
        .code(3)
        .get_output()
        .stderr
        .clone();

    let violations = String::from_utf8(output)
        .unwrap()
        .lines()
        .filter_map(|line| line.strip_prefix("check-structure violation: "))
        .map(str::to_owned)
        .collect::<Vec<_>>();
    assert_eq!(
        violations,
        [
            "[crate graph] crates/gtl-application -> crates/mimux-models (normal) -- only process roots and clients may depend on another module's crates",
            "[crate graph] crates/gtl-cli -> crates/gtl-server (normal) -- only mimux-server hosts a module's server library",
            "[external crate] crates/mimux-models -> sqlx (normal) -- models may not depend on web, gRPC, or storage frameworks",
        ]
    );
}
