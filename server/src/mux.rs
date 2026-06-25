//! zellij multiplexer primitives for sapp-serve. Pure logic (name validation,
//! list parsing, arg building) is unit-tested here; the process side effects
//! live in `list_sessions`/the picker. The legacy multiplexer's `switch-client`/nested-attach
//! handling is intentionally absent — Spike 1 proved `zellij attach --create`
//! works over a PTY even when nested, so one attach path covers every case.

use nutype::nutype;

/// A zellij session name. zellij forbids whitespace and path separators, so we
/// map anything outside `[A-Za-z0-9_-]` to `_` and reject an empty result.
#[nutype(
    sanitize(with = sanitize_name),
    validate(predicate = |s: &str| !s.is_empty()),
    derive(Debug, Clone, PartialEq, Eq, AsRef, Display)
)]
pub struct SessionName(String);

fn sanitize_name(raw: String) -> String {
    raw.trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// Errors from the multiplexer layer. Surfaced through the `anyhow` boundary
/// in callers; `Name` is the one a user can trigger (typing a bad session name).
#[derive(Debug, thiserror::Error)]
pub enum MuxError {
    #[error("invalid session name")]
    Name(#[from] SessionNameError),
}

/// Parse `zellij list-sessions -n` output into LIVE session names only.
/// Drops EXITED (resurrectable, not running) lines; keeps the `(current)` one.
/// The name is the first whitespace-delimited token of each line.
pub fn parse_live_sessions(raw: &str) -> Vec<String> {
    raw.lines()
        .filter(|l| !l.contains("EXITED"))
        .filter_map(|l| l.split_whitespace().next())
        .map(str::to_string)
        .collect()
}

/// The args that attach a client to `name`, creating it if absent. Spike 1
/// confirmed `--create` is correct for both fresh and existing sessions, nested
/// or not — there is no separate "new" verb.
pub fn attach_or_create_args(name: &SessionName) -> Vec<String> {
    vec![
        "attach".into(),
        name.as_ref().to_string(),
        "--create".into(),
    ]
}

/// Attach a client to `raw_name`, creating the session if absent. Validates the
/// name first (the only fallible step); the attach itself is fire-and-forget,
/// mirroring the interactive picker's prior behavior.
///
/// # Errors
///
/// Returns [`MuxError::Name`] when `raw_name` is not a valid session name.
pub fn attach_or_create(zellij: &str, raw_name: &str) -> Result<(), MuxError> {
    let name = SessionName::try_new(raw_name.to_string())?;
    let _ = std::process::Command::new(zellij)
        .args(attach_or_create_args(&name))
        .status();
    Ok(())
}

/// Lists LIVE zellij session names; empty when zellij is absent/has no server.
/// `-n` (no formatting) keeps the EXITED/current markers but strips ANSI so the
/// parser sees clean text.
pub fn list_sessions(zellij: &str) -> Vec<String> {
    std::process::Command::new(zellij)
        .args(["list-sessions", "-n"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| parse_live_sessions(&String::from_utf8_lossy(&o.stdout)))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attach_or_create_rejects_invalid_name() {
        // Empty input fails SessionName validation before any process spawn.
        assert!(matches!(
            attach_or_create("zellij", ""),
            Err(MuxError::Name(_))
        ));
    }

    // Real `zellij list-sessions -n` output (zellij 0.44.3): names, a [Created…]
    // clause, and optional (EXITED…)/(current) markers.
    const RAW: &str = "\
vm-tools [Created 7days 5h 10m 6s ago] (EXITED - attach to resurrect)
notes-owl [Created 6days 1h 48m 39s ago] (EXITED - attach to resurrect)
crm [Created 11h 30m 2s ago]
pwf [Created 11h 10m 9s ago]
ssh [Created 11m 45s ago] (current)";

    #[test]
    fn parse_drops_exited_keeps_live_and_current() {
        assert_eq!(
            parse_live_sessions(RAW),
            vec!["crm".to_string(), "pwf".to_string(), "ssh".to_string()]
        );
    }

    #[test]
    fn parse_empty_input_is_empty() {
        assert!(parse_live_sessions("").is_empty());
    }

    #[test]
    fn session_name_sanitizes_unsafe_chars() {
        let n = SessionName::try_new("my session.x:y".to_string()).unwrap();
        assert_eq!(n.as_ref(), "my_session_x_y");
    }

    #[test]
    fn session_name_rejects_empty_after_sanitize() {
        assert!(SessionName::try_new(String::new()).is_err());
    }

    #[test]
    fn attach_args_are_attach_create() {
        let n = SessionName::try_new("work".to_string()).unwrap();
        assert_eq!(
            attach_or_create_args(&n),
            vec![
                "attach".to_string(),
                "work".to_string(),
                "--create".to_string()
            ]
        );
    }
}
