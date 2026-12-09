//! `just share-zig-cc` together with the Cargo configuration that reads what it writes: the C
//! compiler path Cargo hands a checkout's build scripts, which a compiler cache keys native builds
//! on.

#![cfg(test)]
#![cfg(target_os = "linux")]

use std::{
    fs,
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use tempfile::TempDir;

const WORKSPACE_ROOT: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/..");
const COMPILER_VARIABLE: &str = "CC_x86_64_unknown_linux_gnu";

/// A directory with this workspace's Cargo configuration and C compiler wrapper, and one package
/// whose build script reports the C compiler Cargo names to it.
struct Checkout {
    directory: TempDir,
}

impl Checkout {
    fn new() -> Self {
        let directory = TempDir::new().unwrap();
        let root = directory.path();
        fs::create_dir_all(root.join(".cargo")).unwrap();
        for file in ["config.toml", "zig-cc.toml", "zig-cc"] {
            fs::copy(
                Path::new(WORKSPACE_ROOT).join(".cargo").join(file),
                root.join(".cargo").join(file),
            )
            .unwrap();
        }
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join("src/lib.rs"), "").unwrap();
        fs::write(
            root.join("Cargo.toml"),
            "[package]\nname = \"fixture\"\nversion = \"0.0.0\"\nedition = \"2024\"\n",
        )
        .unwrap();
        fs::write(
            root.join("build.rs"),
            format!(
                "fn main() {{\n    println!(\"cargo::rerun-if-env-changed={COMPILER_VARIABLE}\");\n    \
                 println!(\"cargo::warning=compiler={{}}\", std::env::var(\"{COMPILER_VARIABLE}\").unwrap());\n}}\n"
            ),
        )
        .unwrap();
        Self { directory }
    }

    fn wrapper(&self) -> PathBuf {
        self.directory.path().join(".cargo/zig-cc")
    }

    fn share_zig_cc(&self, cache_home: &Path, mode: &str) -> Output {
        Command::new("just")
            .arg("--justfile")
            .arg(Path::new(WORKSPACE_ROOT).join("justfile"))
            .arg("--working-directory")
            .arg(self.directory.path())
            .args(["share-zig-cc", mode])
            .env("XDG_CACHE_HOME", cache_home)
            .output()
            .unwrap()
    }

    fn share_zig_cc_succeeds(&self, cache_home: &Path, mode: &str) {
        let output = self.share_zig_cc(cache_home, mode);
        assert!(
            output.status.success(),
            "just share-zig-cc {mode} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    /// The C compiler Cargo names to this checkout's build scripts.
    fn compiler(&self) -> PathBuf {
        let output = Command::new("cargo")
            .args(["check", "--offline"])
            .current_dir(self.directory.path())
            .env("CARGO_TARGET_DIR", self.directory.path().join("target"))
            .env("CARGO_BUILD_BUILD_DIR", self.directory.path().join("build"))
            .env("RUSTC_WRAPPER", "")
            // Cargo's `[env]` yields to the environment, which holds this workspace's own value.
            .env_remove(COMPILER_VARIABLE)
            .output()
            .unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "cargo check failed: {stderr}");
        let reported = stderr.lines().find_map(|line| line.split_once("compiler="));
        assert!(
            reported.is_some(),
            "the build script reported no compiler: {stderr}"
        );
        PathBuf::from(reported.unwrap().1)
    }
}

/// The `just` and `cargo` commands a recipe runs, in order, as `just --dry-run` prints them.
fn recipe_commands(recipe: &[&str]) -> Vec<String> {
    let output = Command::new("just")
        .arg("--justfile")
        .arg(Path::new(WORKSPACE_ROOT).join("justfile"))
        .arg("--dry-run")
        .args(recipe)
        .output()
        .unwrap();
    let printed = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "just --dry-run {recipe:?} failed: {printed}"
    );
    printed
        .lines()
        .map(str::trim)
        .filter(|line| line.starts_with("just ") || line.starts_with("cargo "))
        .map(str::to_owned)
        .collect()
}

fn is_executable(path: &Path) -> bool {
    fs::metadata(path).unwrap().permissions().mode() & 0o111 != 0
}

#[test]
fn checkouts_with_one_wrapper_compile_c_through_one_shared_copy_once_each_shared_it() {
    let cache_home = TempDir::new().unwrap();
    let first = Checkout::new();
    let second = Checkout::new();

    assert_eq!(first.compiler(), first.wrapper());
    first.share_zig_cc_succeeds(cache_home.path(), "check");

    first.share_zig_cc_succeeds(cache_home.path(), "write");
    second.share_zig_cc_succeeds(cache_home.path(), "write");

    let shared = first.compiler();
    assert_eq!(second.compiler(), shared);
    assert!(shared.starts_with(cache_home.path()));
    assert_eq!(
        fs::read(&shared).unwrap(),
        fs::read(first.wrapper()).unwrap()
    );
    assert!(is_executable(&shared));
    first.share_zig_cc_succeeds(cache_home.path(), "check");
}

#[test]
fn a_changed_wrapper_fails_the_check_until_shared_again_beside_the_earlier_copy() {
    let cache_home = TempDir::new().unwrap();
    let unchanged = Checkout::new();
    let changed = Checkout::new();
    unchanged.share_zig_cc_succeeds(cache_home.path(), "write");
    changed.share_zig_cc_succeeds(cache_home.path(), "write");
    let earlier_copy = unchanged.compiler();
    let earlier_wrapper = fs::read(unchanged.wrapper()).unwrap();

    let mut wrapper = earlier_wrapper.clone();
    wrapper.extend_from_slice(b"# changed\n");
    fs::write(changed.wrapper(), &wrapper).unwrap();

    let check = changed.share_zig_cc(cache_home.path(), "check");
    assert!(!check.status.success());
    assert!(
        String::from_utf8_lossy(&check.stderr).contains("run `just setup`"),
        "{}",
        String::from_utf8_lossy(&check.stderr)
    );

    changed.share_zig_cc_succeeds(cache_home.path(), "write");
    changed.share_zig_cc_succeeds(cache_home.path(), "check");
    let later_copy = changed.compiler();
    assert_ne!(later_copy, earlier_copy);
    assert_eq!(fs::read(&later_copy).unwrap(), wrapper);
    assert!(is_executable(&later_copy));
    unchanged.share_zig_cc_succeeds(cache_home.path(), "check");
    assert_eq!(fs::read(&earlier_copy).unwrap(), earlier_wrapper);
}

#[test]
fn a_removed_shared_copy_fails_the_check_until_shared_again() {
    let cache_home = TempDir::new().unwrap();
    let checkout = Checkout::new();
    checkout.share_zig_cc_succeeds(cache_home.path(), "write");
    fs::remove_file(checkout.compiler()).unwrap();

    let check = checkout.share_zig_cc(cache_home.path(), "check");
    assert!(!check.status.success());

    checkout.share_zig_cc_succeeds(cache_home.path(), "write");
    checkout.share_zig_cc_succeeds(cache_home.path(), "check");
    assert!(is_executable(&checkout.compiler()));
}

#[test]
fn recipes_that_set_up_build_or_install_share_the_wrapper_before_anything_compiles() {
    let recipes: [&[&str]; 4] = [
        &["prepare-build"],
        &["build"],
        &["install"],
        &["cli", "update"],
    ];
    for recipe in recipes {
        assert_eq!(
            recipe_commands(recipe).first().map(String::as_str),
            Some("just share-zig-cc"),
            "just {recipe:?}"
        );
    }
    let installing: [&[&str]; 2] = [&["update"], &["pet", "install"]];
    for recipe in installing {
        assert!(
            recipe_commands(recipe)
                .first()
                .is_some_and(|command| command.starts_with("just install")),
            "just {recipe:?} installs through `just install`"
        );
    }
    assert_eq!(
        recipe_commands(&["_check-setup"])
            .first()
            .map(String::as_str),
        Some("just share-zig-cc check")
    );
}
