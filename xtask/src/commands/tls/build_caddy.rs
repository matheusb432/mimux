// migrates scripts/build-caddy.sh
use std::path::Path;

use anyhow::{Result, bail};

use crate::caddy;

pub const CADDY_VERSION: &str = "v2.11.3";
pub const DDNS_MODULE: &str = "github.com/caddy-dns/ddns@v0.5.0";

/// Pure build-caddy logic with injected I/O.
///
/// - `resolve_xcaddy`: returns the path to xcaddy, or `None` if not found.
/// - `run_xcaddy`: receives `(xcaddy_path, version, module, out_path)` and runs the build.
/// - `list_modules`: receives the caddy binary path and returns the list of module names.
/// - `sha256_file`: receives the caddy binary path and returns its SHA-256 hex string.
pub fn run_build_caddy(
    root: &Path,
    resolve_xcaddy: &dyn Fn() -> Option<String>,
    run_xcaddy: &dyn Fn(&str, &str, &str, &Path) -> Result<()>,
    list_modules: &dyn Fn(&Path) -> Result<Vec<String>>,
    sha256_file: &dyn Fn(&Path) -> Result<String>,
) -> Result<()> {
    let bin_dir = root.join("bin");
    let out = bin_dir.join("caddy");
    let hash_file = root.join("config").join("caddy.sha256");

    let xcaddy = resolve_xcaddy().ok_or_else(|| {
        anyhow::anyhow!(
            "xcaddy not found. Install it with: go install github.com/caddyserver/xcaddy/cmd/xcaddy@latest\n\
             If already installed, ensure $(go env GOPATH)/bin or GOBIN is on PATH."
        )
    })?;

    std::fs::create_dir_all(&bin_dir)?;
    println!("xcaddy build {CADDY_VERSION} --with {DDNS_MODULE} ...");
    run_xcaddy(&xcaddy, CADDY_VERSION, DDNS_MODULE, &out)?;

    let modules = list_modules(&out)?;
    let module_refs: Vec<&str> = modules.iter().map(String::as_str).collect();
    if !caddy::ddns_module_present(&module_refs) {
        std::fs::remove_file(&out).ok();
        bail!(
            "built caddy is missing dns.providers.ddns - removed {}",
            out.display()
        );
    }

    let sha = sha256_file(&out)?;
    std::fs::write(&hash_file, format!("{sha}\n"))?;
    println!("Built {} (dns.providers.ddns present).", out.display());
    println!("SHA-256 recorded in config/caddy.sha256: {sha}");

    Ok(())
}

/// Production entry point: wires real I/O into `run_build_caddy`.
pub fn exec(root: &Path) -> Result<()> {
    // Require go and sha256sum on PATH before doing anything.
    for tool in ["go", "sha256sum"] {
        if which::which(tool).is_err() {
            bail!("{tool} not found. Install it, then rerun just build-caddy.");
        }
    }

    run_build_caddy(
        root,
        &|| {
            caddy::resolve_go_tool(
                "xcaddy",
                &|t| {
                    which::which(t)
                        .ok()
                        .map(|p| p.to_string_lossy().into_owned())
                },
                &|| std::env::var("GOBIN").ok(),
                &|| std::env::var("GOPATH").ok(),
                &|p| {
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt as _;
                        p.metadata()
                            .map(|m| m.permissions().mode() & 0o111 != 0)
                            .unwrap_or(false)
                    }
                    #[cfg(not(unix))]
                    {
                        p.exists()
                    }
                },
            )
        },
        &|xcaddy, version, module, out| {
            let status = std::process::Command::new(xcaddy)
                .args(["build", version, "--with", module, "--output"])
                .arg(out)
                .status()?;
            if !status.success() {
                bail!("xcaddy build failed (exit {})", status.code().unwrap_or(-1));
            }
            Ok(())
        },
        &|caddy_bin| {
            let out = std::process::Command::new(caddy_bin)
                .arg("list-modules")
                .output()?;
            if !out.status.success() {
                bail!("caddy list-modules failed");
            }
            Ok(String::from_utf8_lossy(&out.stdout)
                .lines()
                .map(str::to_owned)
                .collect())
        },
        &|path| {
            let out = std::process::Command::new("sha256sum").arg(path).output()?;
            if !out.status.success() {
                bail!("sha256sum failed");
            }
            let stdout = String::from_utf8_lossy(&out.stdout);
            Ok(stdout.split_whitespace().next().unwrap_or("").to_owned())
        },
    )
}

// ── tests ─────────────────────────────────────────────────────────────────────
#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use tempfile::TempDir;

    use super::*;

    fn make_root(dir: &TempDir) -> PathBuf {
        let root = dir.path().to_path_buf();
        std::fs::create_dir_all(root.join("config")).unwrap();
        root
    }

    #[test]
    fn build_caddy_writes_sha256_and_prints_success() {
        let dir = TempDir::new().unwrap();
        let root = make_root(&dir);
        let out_caddy = root.join("bin").join("caddy");

        let result = run_build_caddy(
            &root,
            &|| Some("/fake/xcaddy".into()),
            &|_xcaddy, _version, _module, out| {
                // Simulate xcaddy writing the binary
                std::fs::create_dir_all(out.parent().unwrap()).unwrap();
                std::fs::write(out, b"fake-caddy-binary").unwrap();
                Ok(())
            },
            &|_caddy| {
                Ok(vec![
                    "http".into(),
                    "dns.providers.ddns".into(),
                    "tls".into(),
                ])
            },
            &|_path| Ok("abc123def456".into()),
        );

        assert!(result.is_ok(), "expected ok, got: {:?}", result);
        let sha_content =
            std::fs::read_to_string(root.join("config").join("caddy.sha256")).unwrap();
        assert!(
            sha_content.contains("abc123def456"),
            "sha256 file should contain the hash"
        );
        assert!(
            out_caddy.exists(),
            "caddy binary should remain when module check passes"
        );
    }

    #[test]
    fn build_caddy_removes_binary_when_module_missing() {
        let dir = TempDir::new().unwrap();
        let root = make_root(&dir);
        let out_caddy = root.join("bin").join("caddy");

        let result = run_build_caddy(
            &root,
            &|| Some("/fake/xcaddy".into()),
            &|_xcaddy, _version, _module, out| {
                std::fs::create_dir_all(out.parent().unwrap()).unwrap();
                std::fs::write(out, b"fake-caddy-binary").unwrap();
                Ok(())
            },
            &|_caddy| Ok(vec!["http".into(), "tls".into()]), // ddns absent
            &|_path| Ok("abc123".into()),
        );

        assert!(result.is_err());
        let msg = result.unwrap_err().to_string();
        assert!(
            msg.contains("dns.providers.ddns"),
            "error should mention missing module"
        );
        assert!(
            !out_caddy.exists(),
            "caddy binary should be removed when module is missing"
        );
    }

    #[test]
    fn build_caddy_fails_when_xcaddy_not_found() {
        let dir = TempDir::new().unwrap();
        let root = make_root(&dir);

        let result = run_build_caddy(
            &root,
            &|| None, // xcaddy not found
            &|_, _, _, _| Ok(()),
            &|_| Ok(vec![]),
            &|_| Ok("".into()),
        );

        assert!(result.is_err());
        let msg = result.unwrap_err().to_string();
        assert!(
            msg.contains("xcaddy not found"),
            "error should mention xcaddy"
        );
    }
}
