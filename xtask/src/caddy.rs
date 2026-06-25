// migrates scripts/caddy.lib.sh  (Caddy / TLS helpers foundation)
// Functions here are consumed by later xtask TLS verbs; suppress until wired up.
#![allow(dead_code)]

use std::path::Path;

use anyhow::{Result, bail};

use crate::env;

// ── ACME helpers ─────────────────────────────────────────────────────────────

/// Return the ACME directory URL for staging (default) or production.
pub fn acme_ca(prod: bool) -> &'static str {
    if prod {
        "https://acme-v02.api.letsencrypt.org/directory"
    } else {
        "https://acme-staging-v02.api.letsencrypt.org/directory"
    }
}

/// Return the Caddy ACME storage subdirectory name for staging (default) or production.
pub fn acme_storage_dir(prod: bool) -> &'static str {
    if prod {
        "acme-v02.api.letsencrypt.org-directory"
    } else {
        "acme-staging-v02.api.letsencrypt.org-directory"
    }
}

// ── Caddyfile renderer ────────────────────────────────────────────────────────

/// Config bundle consumed by [`build_caddyfile`].
pub struct CaddyfileCfg<'a> {
    pub template: &'a str,
    pub env_file: &'a Path,
    pub data_dir: &'a str,
    pub prod: bool,
}

/// Render a Caddyfile template by substituting `${VAR}` tokens from the env file.
///
/// Reads the five required keys (`DDNS_DOMAIN`, `DDNS_TOKEN`, `CADDY_PORT`,
/// `CADDY_LAN_IP`, `SAPP_PORT`) from `cfg.env_file` via the Task-1 dotenv helpers,
/// then performs a simple string-replace pass over `cfg.template`. Pure: no I/O
/// beyond reading the env file.
pub fn build_caddyfile(cfg: &CaddyfileCfg<'_>) -> Result<String> {
    const REQUIRED: &[&str] = &[
        "DDNS_DOMAIN",
        "DDNS_TOKEN",
        "CADDY_PORT",
        "CADDY_LAN_IP",
        "SAPP_PORT",
    ];
    env::dotenv_require(cfg.env_file, REQUIRED)?;

    let domain = env::dotenv_get(cfg.env_file, "DDNS_DOMAIN")?.unwrap_or_default();
    let token = env::dotenv_get(cfg.env_file, "DDNS_TOKEN")?.unwrap_or_default();
    let port = env::dotenv_get(cfg.env_file, "CADDY_PORT")?.unwrap_or_default();
    let lan_ip = env::dotenv_get(cfg.env_file, "CADDY_LAN_IP")?.unwrap_or_default();
    let sapp_port = env::dotenv_get(cfg.env_file, "SAPP_PORT")?.unwrap_or_default();
    let acme = acme_ca(cfg.prod);

    let out = cfg
        .template
        .replace("${DDNS_DOMAIN}", &domain)
        .replace("${DDNS_TOKEN}", &token)
        .replace("${CADDY_PORT}", &port)
        .replace("${CADDY_LAN_IP}", &lan_ip)
        .replace("${SAPP_PORT}", &sapp_port)
        .replace("${CADDY_DATA_DIR}", cfg.data_dir)
        .replace("${ACME_CA}", acme);

    Ok(out)
}

// ── Binary resolution ─────────────────────────────────────────────────────────

/// Locate the caddy binary: prefer `<root>/bin/caddy` (the repo-local build), then
/// fall back to whatever `which_fn` returns for `"caddy"` (i.e. a PATH lookup).
///
/// `which_fn` is injected so tests never touch the real filesystem or PATH.
pub fn resolve_caddy_exe(root: &Path, which_fn: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    let local = root.join("bin").join("caddy");
    if local.is_file() && is_executable(&local) {
        return Some(local.to_string_lossy().into_owned());
    }
    which_fn("caddy")
}

/// Locate a Go-installed tool.  Resolution order (mirrors `resolve_go_tool` in caddy.lib.sh):
/// 1. `which_fn(tool)` — the tool is on PATH directly.
/// 2. `gobin_fn()` → `<GOBIN>/<tool>` — explicit GOBIN.
/// 3. `gopath_fn()` → `<GOPATH>/bin/<tool>` — fallback via GOPATH.
///
/// All three callables are injected so tests never invoke a real `go env`.
pub fn resolve_go_tool(
    tool: &str,
    which_fn: &dyn Fn(&str) -> Option<String>,
    gobin_fn: &dyn Fn() -> Option<String>,
    gopath_fn: &dyn Fn() -> Option<String>,
    is_exec: &dyn Fn(&Path) -> bool,
) -> Option<String> {
    if let Some(p) = which_fn(tool) {
        return Some(p);
    }

    if let Some(gobin) = gobin_fn().filter(|s| !s.is_empty()) {
        let candidate = Path::new(&gobin).join(tool);
        if is_exec(&candidate) {
            return Some(candidate.to_string_lossy().into_owned());
        }
    }

    if let Some(gopath) = gopath_fn().filter(|s| !s.is_empty()) {
        let candidate = Path::new(&gopath).join("bin").join(tool);
        if is_exec(&candidate) {
            return Some(candidate.to_string_lossy().into_owned());
        }
    }

    None
}

// ── DDNS helpers ───────────────────────────────────────────────────────────

/// Return the DDNS update URL for the given domain, token, and IP address.
/// `ip` may be empty, which leaves the `ip=` parameter blank (DDNS auto-detects).
pub fn ddns_update_url(domain: &str, token: &str, ip: &str) -> String {
    format!("https://www.ddns.example/update?domains={domain}&token={token}&ip={ip}")
}

/// Return true if `"dns.providers.ddns"` appears anywhere in `modules`.
pub fn ddns_module_present(modules: &[&str]) -> bool {
    modules.contains(&"dns.providers.ddns")
}

// ── Certificate helpers ───────────────────────────────────────────────────────

/// Return the expected path to the Caddy-managed cert for `host` under `data_dir`.
///
/// Returns `None` when the file does not exist (mirrors `find_caddy_cert`'s silent return).
pub fn find_caddy_cert(data_dir: &Path, host: &str, prod: bool) -> Option<std::path::PathBuf> {
    let ca_dir = acme_storage_dir(prod);
    let cert = data_dir
        .join("certificates")
        .join(ca_dir)
        .join(host)
        .join(format!("{host}.crt"));
    if cert.is_file() { Some(cert) } else { None }
}

/// Return true when the certificate PEM has not expired at `now`.
///
/// `openssl_checkend` is injected: it receives the PEM text and returns `Ok(true)` when
/// the cert is valid ("not expired"), `Ok(false)` when expired, or an error on parse failure.
/// Production code passes a closure that shells out to `openssl x509 -checkend 0`.
pub fn cert_not_expired(
    pem: &str,
    openssl_checkend: &dyn Fn(&str) -> Result<bool>,
) -> Result<bool> {
    openssl_checkend(pem)
}

// ── LAN IP helpers ────────────────────────────────────────────────────────────

/// Return true only when `expected` equals every address in `addrs` (which must be
/// non-empty). Mirrors `bound_to_address`'s semantics exactly.
pub fn bound_to_address(expected: &str, addrs: &[&str]) -> bool {
    !addrs.is_empty() && addrs.iter().all(|a| *a == expected)
}

/// Parse one-per-line IPv4 addresses from the output of `ip -4 -o addr show scope global`.
///
/// `ip_output` is injected so tests never invoke a real `ip` command.
pub fn local_lan_ipv4s(ip_output: &str) -> Vec<String> {
    // `ip -4 -o addr` format: index  iface  inet  ADDR/PREFIX  scope …
    // The fourth whitespace-delimited field is `ADDR/PREFIX`; strip the prefix.
    ip_output
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            // skip: index, iface, "inet"
            fields
                .nth(3)
                .and_then(|addr_prefix| addr_prefix.split('/').next())
                .map(str::to_owned)
        })
        .collect()
}

/// Assert that `CADDY_LAN_IP` from `env_file` is bound to a local interface.
///
/// `ip_output_fn` is injected (returns the raw `ip -4 -o addr` text) so tests never
/// shell out. On mismatch, writes the same diagnostic as `assert_lan_ip_assigned` in
/// `caddy.lib.sh` (with the actual LAN IPs and the `just ddns-set` fix hint).
pub fn assert_lan_ip_assigned(
    env_file: &Path,
    ip_output_fn: &dyn Fn() -> Option<String>,
) -> Result<()> {
    let lan_ip = env::dotenv_get(env_file, "CADDY_LAN_IP")?;
    let lan_ip = match lan_ip.filter(|s| !s.is_empty()) {
        Some(v) => v,
        None => bail!("missing required .env value: CADDY_LAN_IP"),
    };

    let assigned: Vec<String> = ip_output_fn()
        .map(|out| local_lan_ipv4s(&out))
        .unwrap_or_default();

    if assigned.iter().any(|ip| ip == &lan_ip) {
        return Ok(());
    }

    let mut msg = format!("CADDY_LAN_IP={lan_ip} is not assigned to any local interface.\n");
    if assigned.is_empty() {
        msg.push_str(
            "(could not read local interfaces; is iproute2 / the `ip` command installed?)\n",
        );
    } else {
        msg.push_str("this box's LAN IPv4 address(es):\n");
        for ip in &assigned {
            msg.push_str(&format!("  {ip}\n"));
        }
    }
    msg.push_str(
        "fix: set CADDY_LAN_IP in .env to one of the above, then run `just ddns-set` to repoint DDNS.\n",
    );
    bail!("{msg}");
}

// ── caddy command helper ──────────────────────────────────────────────────────

/// Return the Caddy CLI arguments for running with the given config file.
pub fn caddy_command_args(config_path: &str) -> Vec<String> {
    vec![
        "run".to_owned(),
        "--config".to_owned(),
        config_path.to_owned(),
        "--adapter".to_owned(),
        "caddyfile".to_owned(),
    ]
}

// ── private util ─────────────────────────────────────────────────────────────

#[cfg(unix)]
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt as _;
    path.metadata()
        .map(|m| m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(not(unix))]
fn is_executable(path: &Path) -> bool {
    path.exists()
}

// ─────────────────────────────────────────────────────────────────────────────
#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use tempfile::{NamedTempFile, TempDir};

    use super::*;

    // ── caddy_spec.sh: "returns the staging ACME endpoint by default" ─────────

    #[test]
    fn acme_ca_staging_by_default() {
        assert_eq!(
            acme_ca(false),
            "https://acme-staging-v02.api.letsencrypt.org/directory"
        );
    }

    // ── caddy_spec.sh: "returns the production ACME endpoint when requested" ──

    #[test]
    fn acme_ca_production_when_prod() {
        assert_eq!(
            acme_ca(true),
            "https://acme-v02.api.letsencrypt.org/directory"
        );
    }

    // ── caddy_spec.sh: "renders the Caddyfile from .env values" ─────────────

    const FIXTURE_TEMPLATE: &str = "\
{\n\
\tstorage file_system {\n\
\t\troot ${CADDY_DATA_DIR}\n\
\t}\n\
\tacme_ca ${ACME_CA}\n\
}\n\
\n\
${DDNS_DOMAIN}.ddns.example:${CADDY_PORT} {\n\
\tbind ${CADDY_LAN_IP}\n\
\ttls {\n\
\t\tdns ddns ${DDNS_TOKEN}\n\
\t}\n\
\treverse_proxy 127.0.0.1:${SAPP_PORT}\n\
}\n";

    fn write_fixture_env(dir: &TempDir) -> std::path::PathBuf {
        let path = dir.path().join(".env");
        std::fs::write(
            &path,
            "DDNS_DOMAIN=sample-app\n\
             DDNS_TOKEN=tok-123\n\
             CADDY_PORT=8443\n\
             CADDY_LAN_IP=192.168.1.50\n\
             SAPP_PORT=7681\n",
        )
        .unwrap();
        path
    }

    #[test]
    fn build_caddyfile_renders_from_env() {
        let dir = TempDir::new().unwrap();
        let env_path = write_fixture_env(&dir);

        let out = build_caddyfile(&CaddyfileCfg {
            template: FIXTURE_TEMPLATE,
            env_file: &env_path,
            data_dir: &format!("{}/caddy-data", dir.path().display()),
            prod: true,
        })
        .unwrap();

        assert!(out.contains("sample-app.ddns.example:8443"), "domain:port");
        assert!(out.contains("bind 192.168.1.50"), "bind directive");
        assert!(out.contains("dns ddns tok-123"), "ddns token");
        assert!(
            out.contains("reverse_proxy 127.0.0.1:7681"),
            "reverse proxy"
        );
        assert!(out.contains("acme-v02.api.letsencrypt.org"), "prod ACME CA");
    }

    // ── caddy_spec.sh: "disables Caddy automatic HTTP redirects in the real template" ──
    //   This spec case reads config/Caddyfile.tmpl from the project root. We test
    //   the same invariant by embedding the auto_https line in our fixture template.

    #[test]
    fn build_caddyfile_real_template_has_auto_https_disable() {
        // Read the actual project template to assert the invariant the spec checks.
        let tmpl_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent() // workspace root
            .unwrap()
            .join("config/Caddyfile.tmpl");

        assert!(tmpl_path.exists(), "config/Caddyfile.tmpl must exist");

        let template = std::fs::read_to_string(&tmpl_path).unwrap();
        let dir = TempDir::new().unwrap();
        let env_path = write_fixture_env(&dir);

        let out = build_caddyfile(&CaddyfileCfg {
            template: &template,
            env_file: &env_path,
            data_dir: &format!("{}/caddy-data", dir.path().display()),
            prod: true,
        })
        .unwrap();

        assert!(
            out.contains("auto_https disable_redirects"),
            "auto_https directive"
        );
    }

    // ── caddy_spec.sh: "names a missing required .env key without leaking the token" ──

    #[test]
    fn build_caddyfile_missing_key_error_names_key_not_token() {
        let dir = TempDir::new().unwrap();
        // Write env without CADDY_LAN_IP
        let env_path = dir.path().join(".env");
        std::fs::write(
            &env_path,
            "DDNS_DOMAIN=sample-app\n\
             DDNS_TOKEN=tok-123\n\
             CADDY_PORT=8443\n\
             SAPP_PORT=7681\n",
        )
        .unwrap();

        let err = build_caddyfile(&CaddyfileCfg {
            template: FIXTURE_TEMPLATE,
            env_file: &env_path,
            data_dir: "/tmp/caddy-data",
            prod: false,
        })
        .unwrap_err();

        let msg = err.to_string();
        assert!(
            msg.contains("CADDY_LAN_IP"),
            "error must name the missing key"
        );
        assert!(!msg.contains("tok-123"), "error must not leak the token");
    }

    // ── caddy_spec.sh: "prefers the repo-local caddy binary" ─────────────────

    #[test]
    fn resolve_caddy_exe_prefers_local_bin() {
        let dir = TempDir::new().unwrap();
        let bin_dir = dir.path().join("bin");
        std::fs::create_dir_all(&bin_dir).unwrap();
        let local_caddy = bin_dir.join("caddy");
        std::fs::write(&local_caddy, "#!/bin/sh\n").unwrap();
        // Make executable
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&local_caddy, std::fs::Permissions::from_mode(0o755)).unwrap();
        }

        // which_fn returns something, but local bin must win
        let result = resolve_caddy_exe(dir.path(), &|_| Some("/usr/bin/caddy".into()));
        assert_eq!(result.as_deref(), Some(local_caddy.to_str().unwrap()));
    }

    // ── caddy_spec.sh: "finds a Go-installed tool in GOPATH/bin when not on PATH" ──

    #[test]
    fn resolve_go_tool_falls_back_to_gopath_bin() {
        let dir = TempDir::new().unwrap();
        let gopath_bin = dir.path().join("go").join("bin");
        std::fs::create_dir_all(&gopath_bin).unwrap();
        let xcaddy = gopath_bin.join("xcaddy");
        std::fs::write(&xcaddy, "#!/bin/sh\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            std::fs::set_permissions(&xcaddy, std::fs::Permissions::from_mode(0o755)).unwrap();
        }

        let gopath_str = dir.path().join("go").to_string_lossy().into_owned();

        let result = resolve_go_tool(
            "xcaddy",
            &|_| None,                    // not on PATH
            &|| None,                     // GOBIN empty
            &|| Some(gopath_str.clone()), // GOPATH set
            &|p| {
                // hermetic is_exec: check our temp dir, not host filesystem
                p.exists() && {
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt as _;
                        p.metadata()
                            .map(|m| m.permissions().mode() & 0o111 != 0)
                            .unwrap_or(false)
                    }
                    #[cfg(not(unix))]
                    {
                        true
                    }
                }
            },
        );

        assert_eq!(result.as_deref(), Some(xcaddy.to_str().unwrap()));
    }

    // ── caddy_spec.sh: "builds the ddns update URL without omitting the ip parameter" ──

    #[test]
    fn ddns_update_url_includes_all_params() {
        assert_eq!(
            ddns_update_url("sample-app", "tok", "192.168.1.50"),
            "https://www.ddns.example/update?domains=sample-app&token=tok&ip=192.168.1.50"
        );
    }

    // ── caddy_spec.sh: "detects the ddns provider module" ─────────────────

    #[test]
    fn ddns_module_present_true_when_included() {
        assert!(ddns_module_present(&[
            "http",
            "dns.providers.ddns",
            "tls"
        ]));
    }

    // ── caddy_spec.sh: "fails when the ddns provider module is absent" ────

    #[test]
    fn ddns_module_present_false_when_absent() {
        assert!(!ddns_module_present(&["http", "tls"]));
    }

    // ── caddy_spec.sh: "finds the production cert without being fooled by staging certs" ──

    #[test]
    fn find_caddy_cert_finds_prod_not_staging() {
        let dir = TempDir::new().unwrap();
        let host = "ex.ddns.example";

        let staging_dir = dir
            .path()
            .join("certificates")
            .join("acme-staging-v02.api.letsencrypt.org-directory")
            .join(host);
        let prod_dir = dir
            .path()
            .join("certificates")
            .join("acme-v02.api.letsencrypt.org-directory")
            .join(host);

        std::fs::create_dir_all(&staging_dir).unwrap();
        std::fs::create_dir_all(&prod_dir).unwrap();
        std::fs::write(staging_dir.join(format!("{host}.crt")), "staging").unwrap();
        let prod_cert = prod_dir.join(format!("{host}.crt"));
        std::fs::write(&prod_cert, "prod").unwrap();

        let found = find_caddy_cert(dir.path(), host, true);
        assert_eq!(found.as_deref(), Some(prod_cert.as_path()));
    }

    // ── cert_not_expired: injection seam ─────────────────────────────────────

    #[test]
    fn cert_not_expired_delegates_to_injected_checker() {
        // Valid cert: checker says true
        let result = cert_not_expired("PEM_DATA", &|_| Ok(true));
        assert!(result.unwrap());

        // Expired cert: checker says false
        let result = cert_not_expired("PEM_DATA", &|_| Ok(false));
        assert!(!result.unwrap());
    }

    // ── caddy_spec.sh: "accepts only listeners bound to the expected address" ──

    #[test]
    fn bound_to_address_accepts_matching_single() {
        assert!(bound_to_address("192.168.1.50", &["192.168.1.50"]));
    }

    // ── caddy_spec.sh: "rejects any-address listeners" ───────────────────────

    #[test]
    fn bound_to_address_rejects_mixed_addresses() {
        assert!(!bound_to_address(
            "192.168.1.50",
            &["192.168.1.50", "0.0.0.0"]
        ));
    }

    #[test]
    fn bound_to_address_rejects_empty_list() {
        assert!(!bound_to_address("192.168.1.50", &[]));
    }

    // ── caddy_spec.sh: "passes when CADDY_LAN_IP is bound to a local interface" ──

    #[test]
    fn assert_lan_ip_assigned_passes_when_ip_present() {
        let mut f = NamedTempFile::new().unwrap();
        writeln!(f, "CADDY_LAN_IP=192.0.2.9").unwrap();

        // Inject fake ip output: two IPs, one matches
        let result = assert_lan_ip_assigned(f.path(), &|| {
            Some(
                "2: eth0    inet 192.0.2.9/24 brd 192.0.2.255 scope global eth0\n\
                  3: eth1    inet 10.0.0.1/8 brd 10.255.255.255 scope global eth1\n"
                    .to_owned(),
            )
        });
        assert!(result.is_ok());
    }

    // ── caddy_spec.sh: "fails loud with this box real IPs when CADDY_LAN_IP is not assigned" ──

    #[test]
    fn assert_lan_ip_assigned_fails_loud_with_real_ips() {
        let mut f = NamedTempFile::new().unwrap();
        writeln!(f, "CADDY_LAN_IP=192.0.2.7").unwrap();

        let result = assert_lan_ip_assigned(f.path(), &|| {
            Some("2: eth0    inet 192.0.2.9/24 brd 192.0.2.255 scope global eth0\n".to_owned())
        });

        let err = result.unwrap_err().to_string();
        assert!(
            err.contains("CADDY_LAN_IP=192.0.2.7 is not assigned"),
            "ip mismatch message"
        );
        assert!(err.contains("192.0.2.9"), "shows actual ip");
        assert!(err.contains("just ddns-set"), "includes fix hint");
    }

    // ── caddy_spec.sh: "fails when CADDY_LAN_IP is missing from .env" ────────

    #[test]
    fn assert_lan_ip_assigned_fails_when_key_missing() {
        let mut f = NamedTempFile::new().unwrap();
        writeln!(f, "SOME_OTHER_KEY=value").unwrap();

        let result = assert_lan_ip_assigned(f.path(), &|| {
            Some("2: eth0    inet 192.0.2.9/24 brd 192.0.2.255 scope global eth0\n".to_owned())
        });

        let err = result.unwrap_err().to_string();
        assert!(err.contains("CADDY_LAN_IP"), "must mention the missing key");
    }

    // ── local_lan_ipv4s parser ────────────────────────────────────────────────

    #[test]
    fn local_lan_ipv4s_parses_ip_output() {
        let output = "2: eth0    inet 192.0.2.9/24 brd 192.0.2.255 scope global eth0\n\
                      3: wlan0   inet 10.0.0.5/8 brd 10.255.255.255 scope global wlan0\n";
        let ips = local_lan_ipv4s(output);
        assert_eq!(ips, vec!["192.0.2.9", "10.0.0.5"]);
    }

    #[test]
    fn local_lan_ipv4s_empty_output_returns_empty() {
        assert!(local_lan_ipv4s("").is_empty());
    }
}
