// Ports: scripts/codex-phone-profile.sh + scripts/codex-profile.lib.sh (SSH-0033).
use std::{
    fs,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::Result;
use toml_edit::DocumentMut;

/// Ensure `config.toml` exists; migrate away a legacy `[profiles.phone]` section; write
/// the `phone.config.toml` overlay containing the hardened phone settings.
pub fn exec(codex_dir: &Path) -> Result<()> {
    let config_path = codex_dir.join("config.toml");

    anyhow::ensure!(
        config_path.exists(),
        "Codex config not found at {}",
        config_path.display()
    );

    // Detect and remove legacy [profiles.phone] table.
    let content = fs::read_to_string(&config_path)?;
    if has_legacy_phone_profile(&content) {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let backup = config_path.with_file_name(format!("config.toml.bak-{ts}"));
        fs::copy(&config_path, &backup)?;
        fs::write(&config_path, remove_legacy_phone_profile(&content))?;
        println!("Removed legacy [profiles.phone] table from config.toml (backup written).");
    }

    // Write the phone overlay (idempotent — skip if already current).
    fs::create_dir_all(codex_dir)?;
    let overlay_path = codex_dir.join("phone.config.toml");
    let body = phone_overlay_body();

    if overlay_path.exists() && fs::read_to_string(&overlay_path)? == body {
        println!("phone.config.toml already current - no change.");
    } else {
        fs::write(&overlay_path, body)?;
        println!(
            "Wrote {} (approval_policy=on-request).",
            overlay_path.display()
        );
    }

    println!("Use it: codex --profile phone   (alias: codex -p phone)");
    Ok(())
}

/// Return `true` if `content` contains a `[profiles.phone]` TOML table.
///
/// Ports `has_legacy_phone_profile` from `codex-profile.lib.sh`.
fn has_legacy_phone_profile(content: &str) -> bool {
    let Ok(doc) = content.parse::<DocumentMut>() else {
        return false;
    };
    doc.get("profiles")
        .and_then(|v| v.as_table())
        .and_then(|t| t.get("phone"))
        .is_some()
}

/// Remove the `[profiles.phone]` section (and its entries) from `content`; return the
/// rewritten TOML string with formatting preserved via `toml_edit`.
///
/// Ports `remove_legacy_phone_profile` from `codex-profile.lib.sh`.
fn remove_legacy_phone_profile(content: &str) -> String {
    let Ok(mut doc) = content.parse::<DocumentMut>() else {
        return content.to_owned();
    };
    if let Some(profiles) = doc.get_mut("profiles")
        && let Some(table) = profiles.as_table_mut()
    {
        table.remove("phone");
    }
    // Remove a now-empty profiles table so no stray `[profiles]` header is left.
    if doc
        .get("profiles")
        .and_then(|v| v.as_table())
        .is_some_and(|t| t.is_empty())
    {
        doc.remove("profiles");
    }
    doc.to_string()
}

/// Return the verbatim content of the `phone.config.toml` overlay.
///
/// Ports `phone_overlay_body` from `codex-profile.lib.sh`.
fn phone_overlay_body() -> &'static str {
    "# Hardened profile for phone-attached / mirror-able sessions (spec H4, Option A).\n\
     # Overlaid on ~/.codex/config.toml when invoked with `codex --profile phone`.\n\
     # Re-enable approvals so a remote tap can never silently auto-run a command.\n\
     approval_policy = \"on-request\"\n\
     sandbox_mode = \"workspace-write\"\n"
}

#[cfg(test)]
mod tests {
    use std::fs;

    use tempfile::TempDir;

    use super::*;

    // ── has_legacy_phone_profile ──────────────────────────────────────────────

    /// Spec case: "detects a legacy [profiles.phone] table"
    #[test]
    fn detects_legacy_phone_profile_when_present() {
        let content = "model = \"gpt-5.5\"\n[profiles.phone]\napproval_policy = \"on-request\"\n";
        assert!(has_legacy_phone_profile(content));
    }

    #[test]
    fn does_not_detect_phone_profile_when_absent() {
        let content = "model = \"gpt-5.5\"\n[tui]\nstatus = \"off\"\n";
        assert!(!has_legacy_phone_profile(content));
    }

    #[test]
    fn does_not_detect_phone_profile_in_empty_toml() {
        assert!(!has_legacy_phone_profile(""));
    }

    // ── remove_legacy_phone_profile ───────────────────────────────────────────

    /// Spec case: "removes only the legacy phone profile table"
    #[test]
    fn removes_only_the_legacy_phone_profile_table() {
        let content = "model = \"gpt-5.5\"\n\n[profiles.phone]\napproval_policy = \
                       \"on-request\"\n\n[tui]\nstatus = \"off\"\n";
        let result = remove_legacy_phone_profile(content);
        assert!(
            result.contains("model = \"gpt-5.5\""),
            "model key must be preserved; got:\n{result}"
        );
        assert!(
            result.contains("[tui]"),
            "[tui] section must be preserved; got:\n{result}"
        );
        assert!(
            !result.contains("[profiles.phone]"),
            "[profiles.phone] must be removed; got:\n{result}"
        );
    }

    #[test]
    fn removal_preserves_values_in_remaining_sections() {
        let content = "model = \"gpt-5.5\"\n\n[profiles.phone]\napproval_policy = \
                       \"on-request\"\n\n[tui]\nstatus = \"off\"\n";
        let result = remove_legacy_phone_profile(content);
        assert!(
            result.contains("status = \"off\""),
            "values in surviving sections must be preserved; got:\n{result}"
        );
    }

    // ── phone_overlay_body ────────────────────────────────────────────────────

    /// Spec case: "emits a top-level phone overlay with approvals enabled"
    #[test]
    fn overlay_body_contains_approval_policy_on_request() {
        let body = phone_overlay_body();
        assert!(
            body.contains("approval_policy = \"on-request\""),
            "approval_policy must be on-request; got:\n{body}"
        );
    }

    #[test]
    fn overlay_body_contains_sandbox_mode_workspace_write() {
        let body = phone_overlay_body();
        assert!(
            body.contains("sandbox_mode = \"workspace-write\""),
            "sandbox_mode must be workspace-write; got:\n{body}"
        );
    }

    #[test]
    fn overlay_body_has_no_profiles_section_header() {
        let body = phone_overlay_body();
        assert!(
            !body.contains("[profiles"),
            "overlay must be top-level (no [profiles…]); got:\n{body}"
        );
    }

    // ── exec (end-to-end over temp dir) ──────────────────────────────────────

    #[test]
    fn exec_writes_overlay_when_config_toml_exists() {
        let dir = TempDir::new().unwrap();
        let codex_dir = dir.path();
        fs::write(codex_dir.join("config.toml"), "model = \"gpt-5.5\"\n").unwrap();

        exec(codex_dir).unwrap();

        let overlay = fs::read_to_string(codex_dir.join("phone.config.toml")).unwrap();
        assert!(overlay.contains("approval_policy = \"on-request\""));
        assert!(overlay.contains("sandbox_mode = \"workspace-write\""));
    }

    #[test]
    fn exec_migrates_legacy_phone_profile_in_config_toml() {
        let dir = TempDir::new().unwrap();
        let codex_dir = dir.path();
        fs::write(
            codex_dir.join("config.toml"),
            "model = \"gpt-5.5\"\n\n[profiles.phone]\napproval_policy = \"on-request\"\n",
        )
        .unwrap();

        exec(codex_dir).unwrap();

        let config = fs::read_to_string(codex_dir.join("config.toml")).unwrap();
        assert!(
            !config.contains("[profiles.phone]"),
            "legacy profile must be removed from config.toml; got:\n{config}"
        );
        assert!(
            config.contains("model = \"gpt-5.5\""),
            "other keys must remain in config.toml; got:\n{config}"
        );
    }

    #[test]
    fn exec_fails_when_config_toml_is_missing() {
        let dir = TempDir::new().unwrap();
        let codex_dir = dir.path();
        // No config.toml — exec must error.
        assert!(exec(codex_dir).is_err());
    }
}
