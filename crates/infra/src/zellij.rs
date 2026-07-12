//! zellij adapter: pure list parsing and arg building plus the thin process
//! shell that the server and application layers reuse.

use application::ports::Mux;
pub use domain::terminal::{SessionName, SessionNameError};

/// Errors from the multiplexer layer. Surfaced through the `anyhow` boundary
/// in callers; `Name` is the one a user can trigger (typing a bad session
/// name).
#[derive(Debug, thiserror::Error)]
pub enum MuxError {
    #[error("invalid session name")]
    Name(#[from] SessionNameError),
}

/// The production [`Mux`] backed by `zellij list-sessions -n`.
#[derive(Debug, Clone)]
pub struct ZellijMux {
    pub bin: String,
}

impl Mux for ZellijMux {
    fn list_sessions(&self) -> Vec<String> {
        list_sessions(&self.bin)
    }
}

/// Parse `zellij list-sessions -n` output into LIVE session names only.
/// Drops EXITED (resurrectable, not running) lines; keeps the `(current)` one.
/// The name is the first whitespace-delimited token of each line.
pub fn parse_live_sessions(raw: &str) -> Vec<String> {
    raw.lines()
        .filter(|line| !line.contains("EXITED"))
        .filter_map(|line| line.split_whitespace().next())
        .map(str::to_string)
        .collect()
}

/// The args that attach a client to `name`, creating it if absent. Spike 1
/// confirmed `--create` is correct for both fresh and existing sessions,
/// nested or not — there is no separate "new" verb.
pub fn attach_or_create_args(name: &SessionName) -> Vec<String> {
    vec![
        "attach".into(),
        name.as_ref().to_string(),
        "--create".into(),
    ]
}

/// Attach a client to `raw_name`, creating the session if absent. Validates
/// the name first (the only fallible step); the attach itself is
/// fire-and-forget, mirroring the interactive picker's prior behavior.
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

/// Attach args for a LIVE session — never `--create`: terminal opens must not
/// instantiate sessions (the resolution policy already proved liveness).
#[must_use]
pub fn attach_args(name: &SessionName) -> Vec<String> {
    vec!["attach".into(), name.as_ref().to_string()]
}

/// The terminal vertical's [`ShellClient`]: zellij for attaches, the user's
/// login shell for everything else.
#[derive(Debug, Clone)]
pub struct ZjShellClient {
    pub zellij_bin: String,
    /// Attach children need some cwd; the user's home is the neutral choice.
    pub home: std::path::PathBuf,
}

impl application::ports::ShellClient for ZjShellClient {
    fn live_sessions(&self) -> Vec<String> {
        list_sessions(&self.zellij_bin)
    }

    fn open(
        &self,
        plan: &application::terminal::open::TerminalPlan,
    ) -> anyhow::Result<Box<dyn application::ports::ShellSession>> {
        use application::terminal::open::TerminalPlan;
        match plan {
            TerminalPlan::AttachSession(name) => {
                let spec = application::terminal::child::ChildSpec {
                    program: self.zellij_bin.clone(),
                    args: attach_args(name),
                };
                Ok(Box::new(crate::pty::PtyProcess::spawn(&spec, &self.home)?))
            }
            TerminalPlan::OpenShell { cwd } => {
                Ok(Box::new(crate::pty::PtyProcess::spawn_default_shell(cwd)?))
            }
        }
    }
}

/// Lists LIVE zellij session names; empty when zellij is absent/has no server.
/// `-n` (no formatting) keeps the EXITED/current markers but strips ANSI so
/// the parser sees clean text.
pub fn list_sessions(zellij: &str) -> Vec<String> {
    std::process::Command::new(zellij)
        .args(["list-sessions", "-n"])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| parse_live_sessions(&String::from_utf8_lossy(&output.stdout)))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attach_or_create_rejects_invalid_name() {
        assert!(matches!(
            attach_or_create("zellij", ""),
            Err(MuxError::Name(_))
        ));
    }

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
    fn attach_args_are_attach_create() {
        let name = SessionName::try_new("work".to_string()).unwrap();
        assert_eq!(
            attach_or_create_args(&name),
            vec![
                "attach".to_string(),
                "work".to_string(),
                "--create".to_string()
            ]
        );
    }

    #[test]
    fn attach_args_are_createless() {
        let name = SessionName::try_new("work".to_string()).unwrap();
        assert_eq!(
            attach_args(&name),
            vec!["attach".to_string(), "work".to_string()]
        );
    }
}
