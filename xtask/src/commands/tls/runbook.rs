// migrates scripts/operator-runbook.sh + scripts/operator-runbook.lib.sh
use std::path::Path;

use anyhow::Result;

use crate::env;

/// Config bundle consumed by [`build_operator_runbook`].
#[derive(Debug)]
pub struct RunbookCfg {
    pub domain: String,
    pub token: String,
    pub port: String,
    pub lan_ip: String,
    pub sapp_port: String,
    pub session: String,
    pub acme_prod: bool,
    pub generated_date: String,
}

/// Load the runbook config from a dotenv file.
///
/// Requires `DDNS_DOMAIN`, `DDNS_TOKEN`, `CADDY_PORT`, `CADDY_LAN_IP`, `SAPP_PORT`.
/// `SAPP_SESSION` defaults to `(picker - SAPP_SESSION unset)` when absent or empty.
/// `ACME_PROD=1` enables production cert mode; any other value is staging.
pub fn load_runbook_cfg(env_file: &Path, date: &str) -> Result<RunbookCfg> {
    const REQUIRED: &[&str] = &[
        "DDNS_DOMAIN",
        "DDNS_TOKEN",
        "CADDY_PORT",
        "CADDY_LAN_IP",
        "SAPP_PORT",
    ];
    env::dotenv_require(env_file, REQUIRED)?;

    let domain = env::dotenv_get(env_file, "DDNS_DOMAIN")?.unwrap_or_default();
    let token = env::dotenv_get(env_file, "DDNS_TOKEN")?.unwrap_or_default();
    let port = env::dotenv_get(env_file, "CADDY_PORT")?.unwrap_or_default();
    let lan_ip = env::dotenv_get(env_file, "CADDY_LAN_IP")?.unwrap_or_default();
    let sapp_port = env::dotenv_get(env_file, "SAPP_PORT")?.unwrap_or_default();
    let session = env::dotenv_get(env_file, "SAPP_SESSION")?
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "(picker - SAPP_SESSION unset)".to_owned());
    let acme_prod = env::dotenv_get(env_file, "ACME_PROD")?
        .map(|v| v == "1")
        .unwrap_or(false);

    Ok(RunbookCfg {
        domain,
        token,
        port,
        lan_ip,
        sapp_port,
        session,
        acme_prod,
        generated_date: date.to_owned(),
    })
}

/// Render the Phase-1 operator runbook markdown from a config bundle.
///
/// Pure function — no I/O. Migrates `build_operator_runbook` from `operator-runbook.lib.sh`.
pub fn build_operator_runbook(cfg: &RunbookCfg) -> String {
    let fqdn = format!("{}.ddns.example", cfg.domain);
    let url = format!("https://{}:{}", fqdn, cfg.port);
    let cert_mode = if cfg.acme_prod {
        "production - Let's Encrypt, iOS-trusted"
    } else {
        "STAGING - NOT iOS-trusted (set ACME_PROD=1)"
    };

    format!(
        r#"# Phase 1 Operator Runbook

> sapp over LAN with a real-cert wss terminal - PERSONAL COPY, contains live secrets

_Generated: {date}_

## Read me first

> **DANGER - This file contains live secrets**
> It embeds your DDNS token and LAN details in cleartext and lives in the gitignored secrets/ folder. Do NOT commit it, attach it, screenshot it, or paste it into chat.

## Your values

| Item | Value |
|---|---|
| Public host (open this on the phone) | {url} |
| DDNS label | {domain} |
| DDNS token  (SECRET) | {token} |
| LAN IP (Caddy binds here only) | {lan_ip} |
| Caddy HTTPS port | {port} |
| sapp-serve port (loopback only) | {sapp_port} |
| zellij session | {session} |
| Cert mode | {cert_mode} |

## Bring-up

**Step 1 - Bring up the full environment.**

```sh
just up
```

## iPhone wss gate

Open {url} on the iPhone. Safari should show a trusted certificate for {fqdn} and the terminal should connect over wss.

## Teardown

```sh
just caddy-down
just down
```
"#,
        date = cfg.generated_date,
        url = url,
        domain = cfg.domain,
        token = cfg.token,
        lan_ip = cfg.lan_ip,
        port = cfg.port,
        sapp_port = cfg.sapp_port,
        session = cfg.session,
        cert_mode = cert_mode,
        fqdn = fqdn,
    )
}

/// Production entry point: loads env, renders the runbook, writes to `secrets/`, asserts
/// git-ignore.
pub fn exec(root: &Path) -> Result<()> {
    let env_file = root.join(".env");

    // Match operator-runbook.lib.sh: `generated_date=${2:-$(date +%Y-%m-%d)}`
    let date = std::process::Command::new("date")
        .arg("+%Y-%m-%d")
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .unwrap_or_else(|_| "unknown".to_owned());

    let cfg = load_runbook_cfg(&env_file, &date)?;

    let secrets_dir = root.join("secrets");
    std::fs::create_dir_all(&secrets_dir)?;

    let md_path = secrets_dir.join("phase-1-operator-runbook.md");
    std::fs::write(&md_path, build_operator_runbook(&cfg))?;
    println!("operator-runbook: wrote {}", md_path.display());

    // Mirror operator-runbook.sh: git check-ignore --quiet to confirm path is gitignored.
    let check = std::process::Command::new("git")
        .args([
            "-C",
            root.to_str().unwrap_or("."),
            "check-ignore",
            "--quiet",
            "--",
            md_path.to_str().unwrap_or(""),
        ])
        .status();

    match check {
        Ok(s) if s.success() => {
            println!("OK: gitignored - this file will NOT be committed.");
        }
        _ => {
            eprintln!(
                "WARNING: secrets/ is NOT gitignored here, and this file holds your DDNS token. Do not commit it."
            );
        }
    }

    Ok(())
}

// ── tests ─────────────────────────────────────────────────────────────────────
#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use tempfile::NamedTempFile;

    use super::*;

    fn write_full_env() -> NamedTempFile {
        let mut f = NamedTempFile::new().unwrap();
        write!(
            f,
            "DDNS_DOMAIN=sample-app\n\
             DDNS_TOKEN=tok-uuid-123\n\
             CADDY_PORT=8443\n\
             CADDY_LAN_IP=192.0.2.8\n\
             SAPP_PORT=7681\n\
             SAPP_SESSION=self\n\
             ACME_PROD=1\n"
        )
        .unwrap();
        f
    }

    // ── operator_runbook_spec.sh: 'renders a markdown runbook with live values and warnings' ──

    #[test]
    fn runbook_renders_full_content() {
        let f = write_full_env();
        let cfg = load_runbook_cfg(f.path(), "2026-06-15").unwrap();
        let out = build_operator_runbook(&cfg);

        assert!(out.contains("# Phase 1 Operator Runbook"), "title");
        assert!(out.contains("https://sample-app.ddns.example:8443"), "url");
        assert!(out.contains("tok-uuid-123"), "token present");
        assert!(out.contains("iOS-trusted"), "prod cert mode");
        assert!(out.contains("just up"), "bring-up step");
        assert!(!out.contains("just caddy-up"), "no caddy-up");
        assert!(out.contains("just caddy-down"), "teardown step");
        assert!(out.contains("Do NOT commit"), "secret warning");
        assert!(out.contains("zellij session"), "session row");
    }

    // ── operator_runbook_spec.sh: 'names a missing key without leaking other secrets' ──
    // DDNS_TOKEN deleted: error must name the key but NOT leak sample-app (domain value).

    #[test]
    fn runbook_missing_token_names_key_not_domain() {
        let mut f = NamedTempFile::new().unwrap();
        write!(
            f,
            "DDNS_DOMAIN=sample-app\n\
             CADDY_PORT=8443\n\
             CADDY_LAN_IP=192.0.2.8\n\
             SAPP_PORT=7681\n\
             SAPP_SESSION=self\n\
             ACME_PROD=1\n"
        )
        .unwrap();

        let err = load_runbook_cfg(f.path(), "2026-06-15").unwrap_err();
        let msg = err.to_string();

        assert!(
            msg.contains("DDNS_TOKEN"),
            "error must name the missing key"
        );
        assert!(
            !msg.contains("sample-app"),
            "error must not leak domain value"
        );
    }

    // ── staging cert mode when ACME_PROD != 1 ────────────────────────────────

    #[test]
    fn runbook_renders_staging_cert_mode() {
        let mut f = NamedTempFile::new().unwrap();
        write!(
            f,
            "DDNS_DOMAIN=test-sapp\n\
             DDNS_TOKEN=tok\n\
             CADDY_PORT=8443\n\
             CADDY_LAN_IP=10.0.0.1\n\
             SAPP_PORT=7681\n"
        )
        .unwrap();
        let cfg = load_runbook_cfg(f.path(), "2026-06-15").unwrap();
        let out = build_operator_runbook(&cfg);
        assert!(out.contains("STAGING"), "staging cert mode");
        // staging string is "STAGING - NOT iOS-trusted …" — production has "production …"
        assert!(
            !out.contains("production"),
            "no production label for staging"
        );
    }

    // ── session defaults to picker message when SAPP_SESSION is absent ────────

    #[test]
    fn runbook_session_defaults_when_unset() {
        let mut f = NamedTempFile::new().unwrap();
        write!(
            f,
            "DDNS_DOMAIN=test-sapp\n\
             DDNS_TOKEN=tok\n\
             CADDY_PORT=8443\n\
             CADDY_LAN_IP=10.0.0.1\n\
             SAPP_PORT=7681\n"
        )
        .unwrap();
        let cfg = load_runbook_cfg(f.path(), "2026-06-15").unwrap();
        assert!(
            cfg.session.contains("SAPP_SESSION unset"),
            "session default message"
        );
    }
}
