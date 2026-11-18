//! The environment herdr-core terminals start from: a clean login's, rather than that of
//! whatever process started the core, which hc gives every program it starts.

use std::{
    collections::BTreeMap,
    ffi::{OsStr, OsString},
};

use mimux_models::caller_session_environment::names_caller_session;
pub(super) use mimux_native_service::account::login_shell;

const SHELL: &str = "SHELL";

/// Variables of a program's environment, as `env -0` prints them.
#[derive(Debug, Default, Eq, PartialEq)]
pub(super) struct ProgramEnvironment {
    variables: BTreeMap<OsString, OsString>,
}

impl ProgramEnvironment {
    /// Reads NUL-separated `NAME=value` entries, skipping any without a name.
    pub(super) fn from_env_output(output: &[u8]) -> Self {
        use std::os::unix::ffi::OsStrExt as _;

        let variables = output
            .split(|byte| *byte == 0)
            .filter_map(|entry| {
                let separator = entry.iter().position(|byte| *byte == b'=')?;
                let (name, value) = (&entry[..separator], &entry[separator + 1..]);
                (!name.is_empty()).then(|| {
                    (
                        OsStr::from_bytes(name).into(),
                        OsStr::from_bytes(value).into(),
                    )
                })
            })
            .collect();
        Self { variables }
    }
}

/// A clean login's environment: this process's, without another session's markers, and with
/// `SHELL` naming the user's login shell.
#[derive(Debug, Eq, PartialEq)]
pub(super) struct LoginEnvironment {
    variables: BTreeMap<OsString, OsString>,
}

impl LoginEnvironment {
    /// The Mimux service runs with the user manager's environment, as a login starts with.
    pub(super) fn from_process() -> Self {
        Self::from_variables(std::env::vars_os(), login_shell())
    }

    /// `variables` without another session's markers; `login_shell` replaces their `SHELL`
    /// when known.
    fn from_variables(
        variables: impl IntoIterator<Item = (OsString, OsString)>,
        login_shell: Option<OsString>,
    ) -> Self {
        let mut variables: BTreeMap<_, _> = variables
            .into_iter()
            .filter(|(name, _)| !names_caller_session(name))
            .collect();
        if let Some(login_shell) = login_shell {
            variables.insert(SHELL.into(), login_shell);
        }
        Self { variables }
    }

    pub(super) fn variables(&self) -> &BTreeMap<OsString, OsString> {
        &self.variables
    }

    /// Whether a program started with `program` holds no other session's markers and names this
    /// login's shell.
    pub(super) fn admits(&self, program: &ProgramEnvironment) -> bool {
        !program
            .variables
            .keys()
            .any(|name| names_caller_session(name))
            && program.variables.get(OsStr::new(SHELL)) == self.variables.get(OsStr::new(SHELL))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn variables(entries: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
        entries
            .iter()
            .map(|(name, value)| ((*name).into(), (*value).into()))
            .collect()
    }

    fn program(entries: &[(&str, &str)]) -> ProgramEnvironment {
        let output = entries
            .iter()
            .flat_map(|(name, value)| [name, "=", value, "\0"])
            .collect::<String>();
        ProgramEnvironment::from_env_output(output.as_bytes())
    }

    #[test]
    fn a_login_drops_other_sessions_markers_and_names_the_login_shell() {
        let login = LoginEnvironment::from_variables(
            variables(&[
                ("PATH", "/usr/bin"),
                ("TMUX", "/tmp/tmux-1000/default,1,2"),
                ("TMUX_PANE", "%2"),
                ("HC_TERMINAL_ID", "t3"),
                ("CLAUDE_CODE_SESSION_ID", "conversation"),
                ("CLAUDE_CODE_PLUGIN_DIRS", "/plugins"),
                ("SHELL", "/usr/bin/bash"),
            ]),
            Some("/usr/bin/zsh".into()),
        );

        assert_eq!(
            login.variables().clone(),
            variables(&[
                ("CLAUDE_CODE_PLUGIN_DIRS", "/plugins"),
                ("PATH", "/usr/bin"),
                ("SHELL", "/usr/bin/zsh"),
            ])
            .into_iter()
            .collect()
        );
    }

    #[test]
    fn a_program_starts_clean_only_without_markers_and_with_the_login_shell() {
        let login = LoginEnvironment::from_variables(
            variables(&[("PATH", "/usr/bin")]),
            Some("/usr/bin/zsh".into()),
        );
        let clean = [("PATH", "/bin"), ("SHELL", "/usr/bin/zsh"), ("PWD", "/")];

        assert!(login.admits(&program(&clean)));
        assert!(!login.admits(&program(&[clean[0], clean[1], ("TMUX_PANE", "%2")])));
        assert!(!login.admits(&program(&[clean[1], ("CLAUDECODE", "1")])));
        assert!(!login.admits(&program(&[clean[0], ("SHELL", "/usr/bin/bash")])));
        assert!(!login.admits(&program(&[clean[0]])));
    }

    #[test]
    fn env_output_keeps_values_with_newlines_and_equals_signs() {
        let parsed =
            ProgramEnvironment::from_env_output(b"A=one\ntwo=three\0=nameless\0B=\0broken\0");

        assert_eq!(
            parsed.variables,
            variables(&[("A", "one\ntwo=three"), ("B", "")])
                .into_iter()
                .collect()
        );
    }
}
