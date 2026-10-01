use std::{
    fmt::Write as _,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};

const TAILWIND_VERSION: &str = "v4.3.2";
const SHA256_LINUX_X64: &str = "5036c4fb4328e0bcdbb6065c70d8ac9452e0d4c947113a788a8f94fd390425c1";
const SHA256_LINUX_ARM64: &str = "394ddccc2402cfa3abd97dfba56f3587781a3d6e6ce66e65ceada14beb7664b8";
const SHA256_MACOS_X64: &str = "cef8f110471e889c3c4409055cf8aff33076f58a081867b0dfc6534b290bfbb0";
const SHA256_MACOS_ARM64: &str = "b800b0659dc64b9f03ede5660244d9415d777d5739ae2889280877ca37be742a";
const SHA256_WINDOWS_X64: &str = "224a62a8351d3b8da9d950a4eb1d7176dc901dc4735b47f816f3dfcbc67d8654";

fn host_asset() -> Result<(&'static str, &'static str)> {
    asset_for(std::env::consts::OS, std::env::consts::ARCH)
}

fn asset_for(os: &str, arch: &str) -> Result<(&'static str, &'static str)> {
    match (os, arch) {
        ("linux", "x86_64") => Ok(("tailwindcss-linux-x64", SHA256_LINUX_X64)),
        ("linux", "aarch64") => Ok(("tailwindcss-linux-arm64", SHA256_LINUX_ARM64)),
        ("macos", "x86_64") => Ok(("tailwindcss-macos-x64", SHA256_MACOS_X64)),
        ("macos", "aarch64") => Ok(("tailwindcss-macos-arm64", SHA256_MACOS_ARM64)),
        ("windows", "x86_64") => Ok(("tailwindcss-windows-x64.exe", SHA256_WINDOWS_X64)),
        _ => bail!("no pinned Tailwind asset for {os} {arch}"),
    }
}

fn verify_sha256(bytes: &[u8], expected_hex: &str) -> Result<()> {
    let digest = Sha256::digest(bytes);
    let mut got = String::with_capacity(digest.len() * 2);
    for byte in digest {
        write!(&mut got, "{byte:02x}").context("formatting Tailwind checksum")?;
    }
    if got != expected_hex {
        bail!("Tailwind CLI checksum mismatch: expected {expected_hex}, got {got}");
    }
    Ok(())
}

// Trunk selects the output profile; xtask itself always runs in debug mode.
fn should_minify(trunk_profile: Option<&str>) -> bool {
    trunk_profile == Some("release")
}

fn tailwind_args(input: &str, output: &str, minify: bool) -> Vec<String> {
    let mut a = vec!["-i".into(), input.into(), "-o".into(), output.into()];
    if minify {
        a.push("--minify".into());
    }
    a
}

fn ensure_cli(
    cache_dir: &Path,
    version: &str,
    expected_sha: &str,
    fetch: &dyn Fn(&str, &Path) -> Result<()>,
) -> Result<PathBuf> {
    let version_dir = cache_dir.join(version);
    let bin = version_dir.join(format!("tailwindcss{}", std::env::consts::EXE_SUFFIX));
    if bin.is_file() {
        return Ok(bin);
    }
    std::fs::create_dir_all(&version_dir).context("creating Tailwind cache dir")?;
    // Promote only a checksum-verified download into the trusted cache path.
    let tmp = bin.with_extension("download");
    let promote = || -> Result<()> {
        let (asset, _) = host_asset()?;
        let url = format!(
            "https://github.com/tailwindlabs/tailwindcss/releases/download/{version}/{asset}"
        );
        fetch(&url, &tmp).with_context(|| format!("downloading {url}"))?;
        let bytes = std::fs::read(&tmp).context("reading downloaded Tailwind CLI")?;
        verify_sha256(&bytes, expected_sha)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755))
                .context("chmod +x Tailwind CLI")?;
        }
        std::fs::rename(&tmp, &bin).context("promoting verified Tailwind CLI into the cache")?;
        Ok(())
    };
    if let Err(e) = promote() {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(bin)
}

fn fetch_with_curl(url: &str, dest: &Path) -> Result<()> {
    let status = std::process::Command::new("curl")
        .args(["-fsSL", "--proto", "=https", "-o"])
        .arg(dest)
        .arg(url)
        .status()
        .context("running curl (is it installed?)")?;
    if !status.success() {
        bail!("curl failed (exit {})", status.code().unwrap_or(-1));
    }
    Ok(())
}

pub fn exec(root: &Path) -> Result<()> {
    let cache = root.join(".cache/tailwind");
    let (_, expected_sha) = host_asset()?;
    let bin = ensure_cli(&cache, TAILWIND_VERSION, expected_sha, &fetch_with_curl)?;
    let input = root.join("crates/mimux-browser/src/app/styles/tailwind.css");
    let output_directory = root.join("target/css/mimux");
    std::fs::create_dir_all(&output_directory)
        .with_context(|| format!("creating {}", output_directory.display()))?;
    let output = output_directory.join("generated.css");
    let minify = should_minify(std::env::var("TRUNK_PROFILE").ok().as_deref());
    let args = tailwind_args(&input.to_string_lossy(), &output.to_string_lossy(), minify);
    let status = std::process::Command::new(&bin)
        .args(&args)
        .status()
        .with_context(|| format!("running {}", bin.display()))?;
    if !status.success() {
        bail!("tailwindcss failed (exit {})", status.code().unwrap_or(-1));
    }
    println!("Compiled {} -> {}", input.display(), output.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verify_sha256_accepts_matching_digest() {
        let expected = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert!(verify_sha256(b"abc", expected).is_ok());
    }

    #[test]
    fn verify_sha256_rejects_mismatch_with_context() {
        let err = verify_sha256(b"abc", &"0".repeat(64)).unwrap_err();
        assert!(err.to_string().contains("checksum mismatch"));
    }

    #[test]
    fn tailwind_args_builds_input_output_and_minify() {
        let args = tailwind_args("in.css", "out.css", true);
        assert_eq!(args, vec!["-i", "in.css", "-o", "out.css", "--minify"]);
    }

    #[test]
    fn tailwind_args_omits_minify_when_false() {
        let args = tailwind_args("in.css", "out.css", false);
        assert!(!args.iter().any(|a| a == "--minify"));
    }

    #[test]
    fn ensure_cli_fetches_verifies_and_returns_path() {
        let tmp = tempfile::tempdir().unwrap();
        let sha = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let calls = std::cell::Cell::new(0);
        let fetch = |_url: &str, dest: &std::path::Path| {
            calls.set(calls.get() + 1);
            std::fs::write(dest, b"abc").map_err(Into::into)
        };
        let bin = ensure_cli(tmp.path(), "v4.0.0", sha, &fetch).unwrap();
        assert!(bin.exists());
        assert_eq!(calls.get(), 1, "must fetch when the binary is absent");
        let bin2 = ensure_cli(tmp.path(), "v4.0.0", sha, &fetch).unwrap();
        assert_eq!(bin2, bin);
        assert_eq!(calls.get(), 1, "cached binary must not be re-fetched");
    }

    #[test]
    fn ensure_cli_rejects_a_corrupt_download() {
        let tmp = tempfile::tempdir().unwrap();
        let fetch = |_url: &str, dest: &std::path::Path| {
            std::fs::write(dest, b"tampered").map_err(Into::into)
        };
        let good_sha = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let err = ensure_cli(tmp.path(), "v4.0.0", good_sha, &fetch).unwrap_err();
        assert!(err.to_string().contains("checksum mismatch"));
    }

    #[test]
    fn ensure_cli_does_not_cache_a_rejected_download() {
        let tmp = tempfile::tempdir().unwrap();
        let good_sha = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let bin = tmp
            .path()
            .join("v4.0.0")
            .join(format!("tailwindcss{}", std::env::consts::EXE_SUFFIX));

        let bad_fetch = |_url: &str, dest: &std::path::Path| {
            std::fs::write(dest, b"tampered").map_err(Into::into)
        };
        assert!(ensure_cli(tmp.path(), "v4.0.0", good_sha, &bad_fetch).is_err());
        assert!(
            !bin.exists(),
            "a rejected download must not be left at the trusted cache path"
        );

        let good_fetch =
            |_url: &str, dest: &std::path::Path| std::fs::write(dest, b"abc").map_err(Into::into);
        let got = ensure_cli(tmp.path(), "v4.0.0", good_sha, &good_fetch).unwrap();
        assert_eq!(got, bin);
        assert!(
            bin.exists(),
            "a verified download must be promoted to the cache path"
        );
    }

    #[test]
    fn should_minify_true_only_for_release_profile() {
        assert!(should_minify(Some("release")));
        assert!(!should_minify(Some("debug")));
        assert!(!should_minify(None));
    }
}
