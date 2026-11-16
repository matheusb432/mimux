//! The environment herdr-core terminals start from: a clean login's, rather than that of
//! whatever process started the core, which hc gives every program it starts.

use std::{
    collections::BTreeMap,
    ffi::{OsStr, OsString},
};

use crate::pty::NESTED_MULTIPLEXER_ENVIRONMENT;

/// Names the variables a coding agent exports to the commands it runs, which identify its own
/// session.
const AGENT_SESSION_ENVIRONMENT: [&str; 18] = [
    "AI_AGENT",
    "CLAUDECODE",
    "CLAUDE_CODE_CHILD_SESSION",
    "CLAUDE_CODE_ENABLE_PROMPT_SUGGESTION",
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_CODE_EXECPATH",
    "CLAUDE_CODE_MESSAGING_SOCKET",
    "CLAUDE_CODE_MESSAGING_TOKEN",
    "CLAUDE_CODE_SESSION_ATTENDED",
    "CLAUDE_CODE_SESSION_ID",
    "CLAUDE_CODE_SHELL",
    "CLAUDE_CODE_SHELL_PREFIX",
    "CLAUDE_EFFORT",
    "CLAUDE_PID",
    "CODEX_SANDBOX",
    "CODEX_SANDBOX_NETWORK_DISABLED",
    "CODEX_THREAD_ID",
    "PWF_SESSION",
];

const SHELL: &str = "SHELL";

/// Whether `name` marks the session of the process that set it: a multiplexer pane or a coding
/// agent's command.
fn names_caller_session(name: &OsStr) -> bool {
    NESTED_MULTIPLEXER_ENVIRONMENT
        .iter()
        .chain(&AGENT_SESSION_ENVIRONMENT)
        .any(|caller| name == *caller)
}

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

/// The shell the user's account entry names, which a login starts.
pub(super) fn login_shell() -> Option<OsString> {
    use std::os::unix::ffi::OsStrExt as _;

    // Account entries are short; a larger one reads as unknown.
    let mut buffer = vec![0_u8; 16 * 1024];
    let mut entry = std::mem::MaybeUninit::<libc::passwd>::uninit();
    let mut found = std::ptr::null_mut();
    // `getuid` has no preconditions; `getpwuid_r` writes the entry and the strings it points to
    // only into the buffers passed with their lengths, and sets `found` to the entry or null.
    let status = unsafe {
        libc::getpwuid_r(
            libc::getuid(),
            entry.as_mut_ptr(),
            buffer.as_mut_ptr().cast(),
            buffer.len(),
            &raw mut found,
        )
    };
    if status != 0 || found.is_null() {
        return None;
    }
    // A found entry is initialized, and its shell points into `buffer`, which is still alive.
    let shell = unsafe { std::ffi::CStr::from_ptr((*found).pw_shell) };
    let shell = OsStr::from_bytes(shell.to_bytes());
    (!shell.is_empty()).then(|| shell.to_owned())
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
