//! `tailwind` — provision the pinned Tailwind v4 standalone CLI and compile the
//! client's input stylesheet to the bundled output. Swaps in for the retired
//! stylance CLI as the Trunk `pre_build` hook. No node in the build path.

use std::{
    fmt::Write as _,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use sha2::{Digest, Sha256};

/// Pinned Tailwind release. Version lives in the cache path so a bump
/// re-downloads cleanly.
const TAILWIND_VERSION: &str = "v4.3.2";
const SHA256_LINUX_X64: &str = "5036c4fb4328e0bcdbb6065c70d8ac9452e0d4c947113a788a8f94fd390425c1";
const SHA256_LINUX_ARM64: &str = "394ddccc2402cfa3abd97dfba56f3587781a3d6e6ce66e65ceada14beb7664b8";

/// GitHub release asset name and its pinned checksum for the current build host,
/// as one pair so the two can never drift apart. Linux-first; extend the match if
/// another host is ever supported.
fn host_asset() -> Result<(&'static str, &'static str)> {
    match std::env::consts::ARCH {
        "x86_64" => Ok(("tailwindcss-linux-x64", SHA256_LINUX_X64)),
        "aarch64" => Ok(("tailwindcss-linux-arm64", SHA256_LINUX_ARM64)),
        other => bail!("no pinned Tailwind asset for arch {other} (Linux-first)"),
    }
}

/// Fail unless `bytes` hashes to `expected_hex` (lowercase hex).
fn verify_sha256(bytes: &[u8], expected_hex: &str) -> Result<()> {
    let digest = Sha256::digest(bytes);
    let mut got = String::with_capacity(digest.len() * 2);
    for byte in digest {
        write!(&mut got, "{byte:02x}").expect("writing to a String cannot fail");
    }
    if got != expected_hex {
        bail!("Tailwind CLI checksum mismatch: expected {expected_hex}, got {got}");
    }
    Ok(())
}

/// Whether to emit minified CSS. Keyed off Trunk's `TRUNK_PROFILE` (`"debug"`/`"release"`)
/// rather than xtask's own compile profile, which is always debug under `cargo run`.
fn should_minify(trunk_profile: Option<&str>) -> bool {
    trunk_profile == Some("release")
}

/// Build the argv for a compile run.
fn tailwind_args(input: &str, output: &str, minify: bool) -> Vec<String> {
    let mut a = vec!["-i".into(), input.into(), "-o".into(), output.into()];
    if minify {
        a.push("--minify".into());
    }
    a
}

/// Return the path to the verified CLI under `cache_dir/<version>/tailwindcss`,
/// fetching + checksum-verifying it via `fetch` only if absent.
fn ensure_cli(
    cache_dir: &Path,
    version: &str,
    expected_sha: &str,
    fetch: &dyn Fn(&str, &Path) -> Result<()>,
) -> Result<PathBuf> {
    let bin = cache_dir.join(version).join("tailwindcss");
    if bin.is_file() {
        return Ok(bin);
    }
    std::fs::create_dir_all(bin.parent().unwrap()).context("creating Tailwind cache dir")?;
    // Stage into a sibling temp path so a failed or tampered download never lands at the
    // trusted cache path — only a verified binary is atomically promoted via rename.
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

/// Production fetch seam: stream the asset to `dest` with curl (HTTPS only).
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

/// Top-level verb: ensure the CLI, then compile the client stylesheet.
pub fn exec(root: &Path) -> Result<()> {
    let cache = root.join(".cache/tailwind");
    let (_, expected_sha) = host_asset()?;
    let bin = ensure_cli(&cache, TAILWIND_VERSION, expected_sha, &fetch_with_curl)?;
    let input = root.join("crates/frontend/client/styles/tailwind.css");
    let output = root.join("crates/frontend/client/styles/generated.css");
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
        // sha256("abc") = ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad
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
        // sha256("abc") again — the fake fetch writes b"abc".
        let sha = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let calls = std::cell::Cell::new(0);
        let fetch = |_url: &str, dest: &std::path::Path| {
            calls.set(calls.get() + 1);
            std::fs::write(dest, b"abc").map_err(Into::into)
        };
        let bin = ensure_cli(tmp.path(), "v4.0.0", sha, &fetch).unwrap();
        assert!(bin.exists());
        assert_eq!(calls.get(), 1, "must fetch when the binary is absent");
        // Second call is a cache hit — no re-fetch.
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
        let bin = tmp.path().join("v4.0.0").join("tailwindcss");

        // First fetch writes bad bytes → verify fails and nothing is promoted.
        let bad_fetch = |_url: &str, dest: &std::path::Path| {
            std::fs::write(dest, b"tampered").map_err(Into::into)
        };
        assert!(ensure_cli(tmp.path(), "v4.0.0", good_sha, &bad_fetch).is_err());
        assert!(
            !bin.exists(),
            "a rejected download must not be left at the trusted cache path"
        );

        // A later good fetch (correct sha for its bytes) then succeeds.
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
