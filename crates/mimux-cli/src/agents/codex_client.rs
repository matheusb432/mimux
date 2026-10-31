//! The Codex client a hook's conversation shows in. Codex runs hooks inside its shared
//! app-server daemon, which keeps the environment of wherever it first started, so a hook's own
//! `TMUX_PANE` and `PWF_SESSION` can name another pane and another agent's tasks. The client
//! process that shows the conversation carries the right ones.

use std::path::{Path, PathBuf};

/// The variables a Codex process places its agent by.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct ClientEnvironment {
    pub(super) tmux: Option<String>,
    pub(super) tmux_pane: Option<String>,
    pub(super) pwf_session: Option<String>,
}

impl ClientEnvironment {
    /// This process's own.
    pub(super) fn current() -> Self {
        Self {
            tmux: std::env::var("TMUX").ok(),
            tmux_pane: std::env::var("TMUX_PANE").ok(),
            pwf_session: std::env::var("PWF_SESSION").ok(),
        }
    }

    /// From a process's `NAME=value` entries, as `/proc/<pid>/environ` separates them by NUL.
    fn from_entries<'a>(entries: impl IntoIterator<Item = &'a [u8]>) -> Self {
        let mut environment = Self::default();
        for entry in entries {
            let Some((name, value)) = std::str::from_utf8(entry)
                .ok()
                .and_then(|entry| entry.split_once('='))
            else {
                continue;
            };
            let slot = match name {
                "TMUX" => &mut environment.tmux,
                "TMUX_PANE" => &mut environment.tmux_pane,
                "PWF_SESSION" => &mut environment.pwf_session,
                _ => continue,
            };
            *slot = Some(value.to_owned());
        }
        environment
    }
}

/// A process running Codex on this machine.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct CodexProcess {
    pub(super) arguments: Vec<String>,
    pub(super) working_directory: Option<PathBuf>,
    pub(super) environment: ClientEnvironment,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum CodexProcessRole {
    /// A terminal client someone works in.
    Interactive,
    /// `codex exec`, which another agent or a script runs.
    Unattended,
    /// The app-server daemon and other commands that show no conversation.
    Service,
}

impl CodexProcess {
    fn role(&self) -> CodexProcessRole {
        let named = |names: &[&str]| {
            self.arguments
                .iter()
                .skip(1)
                .any(|argument| names.contains(&argument.as_str()))
        };
        if named(&[
            "app-server",
            "mcp-server",
            "mcp",
            "login",
            "logout",
            "sandbox",
            "debug",
            "apply",
            "cloud",
            "completion",
            "features",
        ]) {
            CodexProcessRole::Service
        } else if named(&["exec"]) {
            CodexProcessRole::Unattended
        } else {
            CodexProcessRole::Interactive
        }
    }
}

/// Where a hook's conversation shows.
#[derive(Debug, Eq, PartialEq)]
pub(super) enum ClientMatch<'a> {
    Client(&'a ClientEnvironment),
    /// An unattended run, which another agent's pane hosts; it reports nothing.
    Unattended,
    /// No client, or several that cannot be told apart.
    Unknown,
    /// No Codex client runs on this machine as far as it can tell, so the hook's own
    /// environment is all there is.
    Unobserved,
}

/// The client that shows `conversation`: the one whose arguments name it, as `codex resume`'s
/// do, else the only one in `working_directory`, else among several there the one in the hook's
/// own pane.
pub(super) fn match_client<'a>(
    processes: &'a [CodexProcess],
    conversation: &str,
    working_directory: Option<&Path>,
    own_pane: Option<&str>,
) -> ClientMatch<'a> {
    let clients: Vec<&CodexProcess> = processes
        .iter()
        .filter(|process| process.role() != CodexProcessRole::Service)
        .collect();
    if clients.is_empty() {
        return ClientMatch::Unobserved;
    }
    let found = |process: &'a CodexProcess| match process.role() {
        CodexProcessRole::Unattended => ClientMatch::Unattended,
        CodexProcessRole::Interactive | CodexProcessRole::Service => {
            ClientMatch::Client(&process.environment)
        }
    };
    if let Some(named) = clients.iter().find(|process| {
        process
            .arguments
            .iter()
            .skip(1)
            .any(|argument| argument == conversation)
    }) {
        return found(named);
    }
    let Some(working_directory) = working_directory else {
        return ClientMatch::Unknown;
    };
    let there: Vec<&CodexProcess> = clients
        .into_iter()
        .filter(|process| process.working_directory.as_deref() == Some(working_directory))
        .collect();
    match there.as_slice() {
        [only] => found(only),
        [] => ClientMatch::Unknown,
        several => {
            let mut in_own_pane = several.iter().filter(|process| {
                own_pane.is_some() && process.environment.tmux_pane.as_deref() == own_pane
            });
            match (in_own_pane.next(), in_own_pane.next()) {
                (Some(only), None) => found(only),
                _ => ClientMatch::Unknown,
            }
        }
    }
}

/// The most process entries read, which bounds a scan of a crowded machine.
#[cfg(target_os = "linux")]
const PROCESSES_SCANNED_MAX: usize = 65_536;
/// The most bytes read from one process's arguments or environment.
#[cfg(target_os = "linux")]
const PROCESS_TEXT_BYTES_MAX: u64 = 1 << 20;

/// This user's Codex processes, by the name their executable gives them.
#[cfg(target_os = "linux")]
pub(super) fn codex_processes() -> Vec<CodexProcess> {
    use std::io::Read as _;

    let read = |path: PathBuf| -> Option<Vec<u8>> {
        let mut bytes = Vec::new();
        std::fs::File::open(path)
            .ok()?
            .take(PROCESS_TEXT_BYTES_MAX)
            .read_to_end(&mut bytes)
            .ok()?;
        Some(bytes)
    };
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    entries
        .take(PROCESSES_SCANNED_MAX)
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_name()
                .to_str()
                .is_some_and(|name| name.bytes().all(|byte| byte.is_ascii_digit()))
        })
        .filter_map(|entry| {
            let process = entry.path();
            let name = read(process.join("comm"))?;
            if name.trim_ascii() != b"codex" {
                return None;
            }
            let arguments = read(process.join("cmdline"))?
                .split(|byte| *byte == 0)
                .filter(|argument| !argument.is_empty())
                .map(|argument| String::from_utf8_lossy(argument).into_owned())
                .collect();
            let environment = read(process.join("environ"))?;
            Some(CodexProcess {
                arguments,
                working_directory: std::fs::read_link(process.join("cwd")).ok(),
                environment: ClientEnvironment::from_entries(environment.split(|byte| *byte == 0)),
            })
        })
        .collect()
}

/// No other platform runs Codex under the daemon this works around.
#[cfg(not(target_os = "linux"))]
pub(super) fn codex_processes() -> Vec<CodexProcess> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn process(arguments: &[&str], directory: &str, pane: &str) -> CodexProcess {
        CodexProcess {
            arguments: arguments
                .iter()
                .map(|argument| (*argument).to_owned())
                .collect(),
            working_directory: Some(PathBuf::from(directory)),
            environment: ClientEnvironment {
                tmux: Some("/tmp/tmux-1000/default,10,0".to_owned()),
                tmux_pane: Some(pane.to_owned()),
                pwf_session: None,
            },
        }
    }

    fn pane<'a>(found: &ClientMatch<'a>) -> Option<&'a str> {
        match found {
            ClientMatch::Client(environment) => environment.tmux_pane.as_deref(),
            ClientMatch::Unattended | ClientMatch::Unknown | ClientMatch::Unobserved => None,
        }
    }

    #[test]
    fn the_daemon_is_never_the_client_and_alone_leaves_the_hook_unobserved() {
        let daemon = process(
            &["codex", "app-server", "--listen", "unix://"],
            "/home/ana",
            "%0",
        );
        assert_eq!(
            match_client(
                std::slice::from_ref(&daemon),
                "thread-1",
                Some(Path::new("/home/ana")),
                Some("%0")
            ),
            ClientMatch::Unobserved
        );
        let client = process(&["codex"], "/work/orchard", "%19");
        let processes = [daemon, client];
        let found = match_client(
            &processes,
            "thread-1",
            Some(Path::new("/work/orchard")),
            Some("%0"),
        );
        assert_eq!(pane(&found), Some("%19"));
    }

    #[test]
    fn a_resumed_client_wins_by_its_conversation_then_the_only_one_in_the_directory() {
        let processes = [
            process(&["codex"], "/work/orchard", "%3"),
            process(&["codex", "resume", "thread-1"], "/work/orchard", "%7"),
        ];
        let found = match_client(
            &processes,
            "thread-1",
            Some(Path::new("/work/orchard")),
            None,
        );
        assert_eq!(pane(&found), Some("%7"));
        let found = match_client(
            &processes[..1],
            "thread-2",
            Some(Path::new("/work/orchard")),
            None,
        );
        assert_eq!(pane(&found), Some("%3"));
        assert_eq!(
            match_client(
                &processes[..1],
                "thread-2",
                Some(Path::new("/work/quill")),
                None
            ),
            ClientMatch::Unknown
        );
    }

    #[test]
    fn several_clients_in_one_directory_need_the_hook_s_own_pane_to_tell_them_apart() {
        let processes = [
            process(&["codex"], "/work/orchard", "%3"),
            process(&["codex"], "/work/orchard", "%7"),
        ];
        let directory = Some(Path::new("/work/orchard"));
        assert_eq!(
            pane(&match_client(&processes, "thread-1", directory, Some("%7"))),
            Some("%7")
        );
        assert_eq!(
            match_client(&processes, "thread-1", directory, Some("%0")),
            ClientMatch::Unknown
        );
        assert_eq!(
            match_client(&processes, "thread-1", None, Some("%7")),
            ClientMatch::Unknown
        );
    }

    #[test]
    fn an_unattended_run_reports_nothing() {
        let processes = [process(
            &["codex", "exec", "--json", "go"],
            "/work/orchard",
            "%0",
        )];
        assert_eq!(
            match_client(
                &processes,
                "thread-1",
                Some(Path::new("/work/orchard")),
                Some("%0")
            ),
            ClientMatch::Unattended
        );
    }

    #[test]
    fn a_process_environment_gives_its_pane_and_tasks() {
        let entries = [
            b"HOME=/home/ana".as_slice(),
            b"TMUX=/tmp/tmux-1000/default,10,0",
            b"TMUX_PANE=%19",
            b"PWF_SESSION=s1:codex:ORB-12",
            b"broken",
        ];
        assert_eq!(
            ClientEnvironment::from_entries(entries),
            ClientEnvironment {
                tmux: Some("/tmp/tmux-1000/default,10,0".to_owned()),
                tmux_pane: Some("%19".to_owned()),
                pwf_session: Some("s1:codex:ORB-12".to_owned()),
            }
        );
    }
}
