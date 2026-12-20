//! Mimux replacement for the published build script; see MIMUX-PATCH.md.
//!
//! Builds the static libghostty-vt archive from the pinned Ghostty source that
//! `just fetch-ghostty-vt` caches, with Zig resolving packages only from that
//! cache. This script never touches the network.

use std::collections::BTreeSet;
use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

const PIN: &str = include_str!("ghostty-pin.env");
const FETCH_HINT: &str = "run `just setup` (or `just fetch-ghostty-vt`) in the Mimux checkout";

fn main() {
    // docs.rs has no Zig toolchain; the checked-in bindings document the API.
    if env::var_os("DOCS_RS").is_some() {
        return;
    }

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=ghostty-pin.env");
    for variable in [
        "XDG_CACHE_HOME",
        "HOME",
        "ZIG",
        "LIBGHOSTTY_VT_SYS_CPU",
        "LIBGHOSTTY_VT_SYS_OPTIMIZE",
    ] {
        println!("cargo:rerun-if-env-changed={variable}");
    }

    let commit = pinned("GHOSTTY_COMMIT");
    let cache = ghostty_cache_directory(commit);
    // The fetch recipe keeps each patch set's source apart, named by its digest's first 16 digits.
    let patches_digest = pinned("GHOSTTY_PATCHES_SHA256");
    let source = cache.join(format!(
        "source-{}",
        patches_digest.get(..16).unwrap_or(patches_digest)
    ));
    let packages = cache.join("zig-pkg");
    if !source.join("build.zig").is_file() || !packages.is_dir() {
        panic!(
            "the libghostty-vt build input for Ghostty {commit} is missing from {}; {FETCH_HINT}",
            cache.display()
        );
    }
    // A finished fetch is immutable, so only a changed pin or a refetch rebuilds.
    println!(
        "cargo:rerun-if-changed={}",
        source.join("build.zig.zon").display()
    );

    let out_dir = PathBuf::from(required_env("OUT_DIR"));
    let install_prefix = out_dir.join("ghostty-install");
    let zig = resolve_zig(commit, &source);
    // Zig keys its build cache on what it compiles, so checkouts on this pin share one and only
    // the first of them compiles.
    let build_cache = cache.join("zig-cache");
    run_zig_build(&zig, &source, &packages, &build_cache, &install_prefix);

    let built_archive = install_prefix.join("lib").join("libghostty-vt.a");
    let include_directory = install_prefix.join("include");
    assert!(
        built_archive.is_file(),
        "zig build did not produce {}",
        built_archive.display()
    );
    let library_directory = out_dir.join("ghostty-lib");
    localize_c_library_definitions(&built_archive, &library_directory);
    println!(
        "cargo:rustc-link-search=native={}",
        library_directory.display()
    );
    println!("cargo:rustc-link-lib=static=ghostty-vt");
    println!("cargo:include={}", include_directory.display());
}

/// Copies the archive into `library_directory` with its weak C library definitions made local.
///
/// The archive bundles Zig's compiler runtime, which defines C library functions such as `memcmp`
/// weakly. The linker prefers a static definition, even a weak one, over glibc's shared one, so
/// left global they would replace glibc's vectorized versions in the whole binary, Rust code
/// included. Local, they still serve their own object file, and every other caller reaches glibc.
fn localize_c_library_definitions(archive: &Path, library_directory: &Path) {
    std::fs::create_dir_all(library_directory).unwrap_or_else(|error| {
        panic!("failed to create {}: {error}", library_directory.display())
    });
    let names = weak_c_library_definitions(archive);
    // Ubuntu 24.04's GNU objcopy rejects the absolute member paths in Zig archives.
    let copy = |tool: &str| {
        Command::new(tool)
            .args(names.iter().map(|name| format!("--localize-symbol={name}")))
            .arg(archive)
            .arg(library_directory.join("libghostty-vt.a"))
            .status()
    };
    let status = match copy("llvm-objcopy") {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => copy("objcopy"),
        result => result,
    }
    .unwrap_or_else(|error| panic!("failed to run objcopy: {error}"));
    assert!(
        status.success(),
        "objcopy failed with {status} localizing {}",
        archive.display()
    );
}

/// Weak definitions outside the `_`-prefixed names the C standard reserves for the
/// implementation, which is where the runtime's own helpers such as `__udivti3` live.
fn weak_c_library_definitions(archive: &Path) -> BTreeSet<String> {
    let output = Command::new("nm")
        .args(["--defined-only", "--extern-only", "--format=posix"])
        .arg(archive)
        .output()
        .unwrap_or_else(|error| panic!("failed to run nm from binutils: {error}"));
    assert!(
        output.status.success(),
        "nm failed with {} listing {}: {}",
        output.status,
        archive.display(),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let name = fields.next()?;
            let kind = fields.next()?;
            (kind == "W" && !name.starts_with('_')).then(|| name.to_owned())
        })
        .collect()
}

fn pinned(key: &str) -> &'static str {
    PIN.lines()
        .find_map(|line| line.strip_prefix(key)?.strip_prefix('='))
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| panic!("ghostty-pin.env must define {key}"))
}

/// Mirrors the `fetch-ghostty-vt` recipe so every checkout and worktree shares one fetch.
fn ghostty_cache_directory(commit: &str) -> PathBuf {
    let cache_home = env::var_os("XDG_CACHE_HOME")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))
        .unwrap_or_else(|| panic!("neither XDG_CACHE_HOME nor HOME is set; {FETCH_HINT}"));
    cache_home.join("mimux").join("ghostty-vt").join(commit)
}

/// `ZIG`, else `zig` on `PATH`.
fn resolve_zig(commit: &str, source: &Path) -> PathBuf {
    let zig = env::var_os("ZIG").map_or_else(|| PathBuf::from("zig"), PathBuf::from);
    let required = minimum_zig_version(source);
    let found = Command::new(&zig)
        .arg("version")
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_owned());
    if found
        .as_deref()
        .is_some_and(|found| zig_release_satisfies(found, &required))
    {
        return zig;
    }
    panic!(
        "Ghostty {commit} needs a Zig {required} release, but {} reports {}; put one on PATH or \
         point ZIG at it",
        zig.display(),
        found.as_deref().unwrap_or("no version"),
    );
}

fn minimum_zig_version(source: &Path) -> String {
    let manifest_path = source.join("build.zig.zon");
    let manifest = std::fs::read_to_string(&manifest_path).unwrap_or_else(|error| {
        panic!(
            "failed to read {}: {error}; {FETCH_HINT}",
            manifest_path.display()
        )
    });
    manifest
        .lines()
        .find_map(|line| line.trim().strip_prefix(".minimum_zig_version = \""))
        .and_then(|rest| rest.split('"').next())
        .map(str::to_owned)
        .unwrap_or_else(|| {
            panic!(
                "{} declares no minimum_zig_version",
                manifest_path.display()
            )
        })
}

/// Ghostty accepts only its major.minor; development builds such as `0.17.0-dev.1+abc` predate the
/// release API and are rejected.
fn zig_release_satisfies(found: &str, required: &str) -> bool {
    let parse = |version: &str| -> Option<[u32; 3]> {
        let mut parts = version.split('.').map(|part| part.parse::<u32>().ok());
        let version = [parts.next()??, parts.next()??, parts.next()??];
        parts.next().is_none().then_some(version)
    };
    match (parse(found), parse(required)) {
        (Some([major, minor, patch]), Some([major_required, minor_required, patch_required])) => {
            major == major_required && minor == minor_required && patch >= patch_required
        }
        _ => false,
    }
}

fn run_zig_build(
    zig: &Path,
    source: &Path,
    packages: &Path,
    build_cache: &Path,
    install_prefix: &Path,
) {
    let cpu = env::var("LIBGHOSTTY_VT_SYS_CPU").unwrap_or_else(|_| "baseline".to_owned());
    let mut build = Command::new(zig);
    build
        .arg("build")
        .arg("-Demit-lib-vt=true")
        .arg(format!("-Doptimize={}", zig_optimize_mode()))
        // Zig otherwise targets the build host's CPU features.
        .arg(format!("-Dcpu={cpu}"))
        .arg("-Demit-xcframework=false")
        .arg("-Dapp-runtime=none")
        // `--system` disables Zig package fetching; packages come only from the cache.
        .arg("--system")
        .arg(packages)
        .arg("--prefix")
        .arg(install_prefix)
        .arg("--cache-dir")
        .arg(build_cache)
        .current_dir(source);
    // Cargo's job limit bounds Zig's parallelism too.
    if let Ok(jobs) = env::var("NUM_JOBS") {
        build.arg(format!("-j{jobs}"));
    }
    let target = required_env("TARGET");
    if target != required_env("HOST") {
        build.arg(format!("-Dtarget={}", zig_target(&target)));
    }

    let status = build
        .status()
        .unwrap_or_else(|error| panic!("failed to run {}: {error}", zig.display()));
    assert!(
        status.success(),
        "zig build of libghostty-vt failed with {status}; a missing package means the cache is \
         incomplete: {FETCH_HINT}"
    );
}

/// ReleaseFast for every Cargo profile: terminal throughput should not depend on the profile,
/// and Mimux's dev profile builds dependencies without debug info anyway.
fn zig_optimize_mode() -> String {
    match env::var("LIBGHOSTTY_VT_SYS_OPTIMIZE") {
        Ok(mode) => match mode.as_str() {
            "Debug" | "ReleaseSafe" | "ReleaseFast" | "ReleaseSmall" => mode,
            other => panic!(
                "LIBGHOSTTY_VT_SYS_OPTIMIZE must be Debug, ReleaseSafe, ReleaseFast, or ReleaseSmall, not {other:?}"
            ),
        },
        Err(_) => "ReleaseFast".to_owned(),
    }
}

fn zig_target(target: &str) -> &'static str {
    match target {
        "x86_64-unknown-linux-gnu" => "x86_64-linux-gnu",
        "x86_64-unknown-linux-musl" => "x86_64-linux-musl",
        "aarch64-unknown-linux-gnu" => "aarch64-linux-gnu",
        "aarch64-unknown-linux-musl" => "aarch64-linux-musl",
        other => panic!("libghostty-vt cross-compilation supports Linux targets only, not {other}"),
    }
}

fn required_env(name: &str) -> String {
    env::var(name).unwrap_or_else(|_| panic!("Cargo must set {name} for build scripts"))
}
