use std::{
    fmt::Write as _,
    fs,
    os::{fd::AsFd as _, unix::fs::PermissionsExt as _},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

use anyhow::{Context as _, Result, ensure};
use sha2::{Digest as _, Sha256};

const VERSION: &str = "1.3.1";
const SHA256: &str = "3349d25600ffbda281197a18314f7d18791969cffe9474f0ff16a45a9ebfccdb";
const IMAGE: &str = "mimux-ghostty-builder:1.3.1";
const ASSETS: &[(&str, &[u8])] = &[
    ("Dockerfile", include_bytes!("setup/Dockerfile")),
    ("gtk.patch", include_bytes!("setup/gtk.patch")),
    ("LICENSE.ghostty", include_bytes!("setup/LICENSE.ghostty")),
];
const CONTROL_ASSETS: &[(&str, &[u8])] = &[
    ("control.zig", include_bytes!("setup/control.zig")),
    ("control.xml", include_bytes!("setup/control.xml")),
    (
        "control/protocol.zig",
        include_bytes!("setup/control/protocol.zig"),
    ),
    (
        "control/request.zig",
        include_bytes!("setup/control/request.zig"),
    ),
    (
        "control/retirement.zig",
        include_bytes!("setup/control/retirement.zig"),
    ),
    ("control/tabs.zig", include_bytes!("setup/control/tabs.zig")),
    (
        "control/window.zig",
        include_bytes!("setup/control/window.zig"),
    ),
];
const BUILD_ARGS: &[&str] = &[
    "zig",
    "build",
    "-j2",
    "-p",
    "/output",
    "-Doptimize=ReleaseFast",
    "-Demit-docs=false",
    "-fno-sys=gtk4-layer-shell",
    "-fsys=fontconfig",
    "-fsys=freetype",
    "-fsys=libpng",
    "-fsys=zlib",
];

pub fn install(directory: &Path, cache: &Path) -> Result<PathBuf> {
    ensure!(
        std::env::consts::ARCH == "x86_64",
        "Ghostty setup currently supports Linux x86_64"
    );
    fs::create_dir_all(directory)?;
    let directory = directory.canonicalize()?;
    let _installation_lock = lock(&directory)?;
    let identity = bundle_identity()?;
    let destination = directory.join(&identity);
    if destination.join(".mimux-bundle").is_file() && validate_bundle(&destination).is_ok() {
        return Ok(destination.join("bin/ghostty"));
    }
    fs::create_dir_all(cache)?;
    let cache = cache.canonicalize()?;
    ensure!(
        cache != directory,
        "the build cache must differ from the installation directory"
    );
    let _cache_lock = lock(&cache)?;
    run(
        command("docker", 20).args(["info", "--format", "{{.ServerVersion}}"]),
        "checking Docker (install Docker and make its daemon accessible before running setup)",
    )?;
    let integration = cache.join("integration");
    fs::create_dir_all(&integration)?;
    for (name, contents) in ASSETS.iter().chain(CONTROL_ASSETS) {
        write_asset(&integration, name, contents)?;
    }
    let archive = download(&cache)?;
    run(
        command("tar", 120)
            .arg("-xzf")
            .arg(archive)
            .arg("-C")
            .arg(&cache),
        "extracting the verified Ghostty source",
    )?;
    let source = cache.join(format!("ghostty-{VERSION}"));
    run(
        command("git", 30)
            .args(["apply", "--unsafe-paths", "--directory"])
            .arg(&source)
            .arg(integration.join("gtk.patch")),
        "applying the Mimux control extension",
    )?;
    for (name, contents) in CONTROL_ASSETS {
        write_asset(&source.join("src/apprt/gtk"), name, contents)?;
    }
    run(
        command("docker", 1200)
            .args(["build", "--tag", IMAGE])
            .arg(&integration),
        "building the isolated Ghostty toolchain",
    )?;
    let staging = tempfile::tempdir_in(&directory)?;
    let output = staging.path().join("bundle");
    let zig_cache = cache.join("build");
    fs::create_dir_all(&zig_cache)?;
    fs::create_dir(&output)?;
    let user = format!("{}:{}", user_identity("-u")?, user_identity("-g")?);
    let container = format!("mimux-ghostty-{}", std::process::id());
    let result = run(
        command("docker", 1800)
            .args([
                "run",
                "--rm",
                "--name",
                &container,
                "--user",
                &user,
                "--cpus=2",
                "--memory=8g",
                "--pids-limit=512",
            ])
            .arg("--volume")
            .arg(format!("{}:/source", source.display()))
            .arg("--volume")
            .arg(format!("{}:/cache", zig_cache.display()))
            .arg("--volume")
            .arg(format!("{}:/output", output.display()))
            .arg(IMAGE)
            .args(BUILD_ARGS),
        "compiling the managed Ghostty bundle",
    );
    if result.is_err() {
        let _ = command("docker", 20)
            .args(["rm", "--force", &container])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    result?;
    let license_directory = output.join("share/doc/ghostty");
    fs::create_dir_all(&license_directory)?;
    fs::copy(
        integration.join("LICENSE.ghostty"),
        license_directory.join("LICENSE"),
    )?;
    publish_bundle(&output, &destination)?;
    Ok(destination.join("bin/ghostty"))
}

fn bundle_identity() -> Result<String> {
    let mut digest = Sha256::new();
    digest.update(SHA256);
    for (name, contents) in ASSETS.iter().chain(CONTROL_ASSETS) {
        digest.update(name);
        digest.update(contents);
    }
    for argument in BUILD_ARGS {
        digest.update(argument);
    }
    let mut identity = format!("{VERSION}-");
    for byte in digest.finalize() {
        write!(&mut identity, "{byte:02x}")?;
    }
    Ok(identity)
}

fn write_asset(directory: &Path, name: &str, contents: &[u8]) -> Result<()> {
    let destination = directory.join(name);
    if let Some(parent) = destination.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(destination, contents)?;
    Ok(())
}

fn lock(directory: &Path) -> Result<fs::File> {
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(directory.join("setup.lock"))?;
    file.try_lock()
        .with_context(|| format!("Ghostty setup is already using `{}`", directory.display()))?;
    Ok(file)
}

fn validate_bundle(bundle: &Path) -> Result<()> {
    let binary = bundle.join("bin/ghostty");
    let metadata = fs::metadata(&binary).context("Ghostty build did not produce its executable")?;
    ensure!(
        metadata.is_file() && metadata.permissions().mode() & 0o111 != 0,
        "Ghostty build did not produce an executable file"
    );
    ensure!(
        bundle.join("share/ghostty").is_dir() && bundle.join("lib").is_dir(),
        "Ghostty build did not produce its resources and shared libraries"
    );
    Ok(())
}

fn publish_bundle(staged: &Path, destination: &Path) -> Result<()> {
    validate_bundle(staged)?;
    fs::write(staged.join(".mimux-bundle"), bundle_identity()?)?;
    if destination.exists() {
        ensure!(
            destination.join(".mimux-bundle").is_file(),
            "refusing to replace an unmanaged Ghostty directory at `{}`",
            destination.display()
        );
        rustix::fs::renameat_with(
            rustix::fs::CWD,
            staged,
            rustix::fs::CWD,
            destination,
            rustix::fs::RenameFlags::EXCHANGE,
        )?;
    } else {
        fs::rename(staged, destination)?;
    }
    Ok(())
}

fn download(cache: &Path) -> Result<PathBuf> {
    let archive = cache.join(format!("ghostty-{VERSION}.tar.gz"));
    if !archive.is_file() {
        let temporary = archive.with_extension("download");
        run(
            command("curl", 400)
                .args(["--fail", "--location", "--retry", "2", "--max-time", "120"])
                .arg("--output")
                .arg(&temporary)
                .arg(format!(
                    "https://release.files.ghostty.org/{VERSION}/ghostty-{VERSION}.tar.gz"
                )),
            "downloading Ghostty source",
        )?;
        verify(&temporary)?;
        fs::rename(temporary, &archive)?;
    }
    verify(&archive)?;
    Ok(archive)
}

fn verify(path: &Path) -> Result<()> {
    let digest = Sha256::digest(fs::read(path)?);
    let mut actual = String::with_capacity(64);
    for byte in digest {
        write!(&mut actual, "{byte:02x}")?;
    }
    ensure!(
        actual == SHA256,
        "Ghostty source checksum mismatch at `{}`; remove this cached archive and rerun `mimux ghostty setup`",
        path.display()
    );
    Ok(())
}

fn user_identity(argument: &str) -> Result<String> {
    let output = command("id", 5).arg(argument).output()?;
    ensure!(
        output.status.success(),
        "reading the build user's identity failed"
    );
    Ok(String::from_utf8(output.stdout)?.trim().to_owned())
}

fn command(program: &str, seconds: u16) -> Command {
    let mut command = Command::new("timeout");
    command.args(["--kill-after=10s", &format!("{seconds}s"), program]);
    command
}

fn run(command: &mut Command, label: &str) -> Result<()> {
    eprintln!("{label}");
    let status = command
        .stdin(Stdio::null())
        .stdout(std::io::stderr().as_fd().try_clone_to_owned()?)
        .status()
        .with_context(|| {
            format!(
                "{label}: starting command (requires Docker, curl, git, tar, and GNU coreutils)"
            )
        })?;
    ensure!(status.success(), "{label}: {status}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn staged_bundle(root: &Path, name: &str) -> PathBuf {
        let bundle = root.join(name);
        fs::create_dir_all(bundle.join("bin")).unwrap();
        fs::create_dir_all(bundle.join("share/ghostty")).unwrap();
        fs::create_dir_all(bundle.join("lib")).unwrap();
        let binary = bundle.join("bin/ghostty");
        fs::write(&binary, name).unwrap();
        fs::set_permissions(binary, fs::Permissions::from_mode(0o755)).unwrap();
        bundle
    }

    #[test]
    fn installation_keeps_previous_bundle_until_a_complete_replacement_exists() {
        let root = tempfile::tempdir().unwrap();
        let destination = root.path().join("installed");
        let original = staged_bundle(root.path(), "original");
        publish_bundle(&original, &destination).unwrap();
        let replacement = staged_bundle(root.path(), "replacement");
        fs::remove_dir(replacement.join("lib")).unwrap();
        assert!(publish_bundle(&replacement, &destination).is_err());
        assert_eq!(
            fs::read_to_string(destination.join("bin/ghostty")).unwrap(),
            "original"
        );
        fs::create_dir(replacement.join("lib")).unwrap();
        publish_bundle(&replacement, &destination).unwrap();
        assert_eq!(
            fs::read_to_string(destination.join("bin/ghostty")).unwrap(),
            "replacement"
        );
        assert_eq!(
            fs::read_to_string(replacement.join("bin/ghostty")).unwrap(),
            "original"
        );
    }

    #[test]
    fn installation_refuses_to_replace_an_unmanaged_directory() {
        let root = tempfile::tempdir().unwrap();
        let destination = staged_bundle(root.path(), "personal");
        let staged = staged_bundle(root.path(), "managed");
        assert!(publish_bundle(&staged, &destination).is_err());
        assert_eq!(
            fs::read_to_string(destination.join("bin/ghostty")).unwrap(),
            "personal"
        );
    }

    #[test]
    fn installed_bundle_can_be_selected_again_without_build_tools_or_cache() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("installed");
        fs::create_dir(&directory).unwrap();
        let staged = staged_bundle(root.path(), "staged");
        let destination = directory.join(bundle_identity().unwrap());
        publish_bundle(&staged, &destination).unwrap();
        let cache = root.path().join("unused-cache");
        assert_eq!(
            install(&directory, &cache).unwrap(),
            destination.join("bin/ghostty")
        );
        assert!(!cache.exists());
    }

    #[test]
    fn source_checksum_rejects_unverified_downloads() {
        let file = tempfile::NamedTempFile::new().unwrap();
        fs::write(file.path(), "unverified source").unwrap();
        assert!(verify(file.path()).is_err());
    }
}
