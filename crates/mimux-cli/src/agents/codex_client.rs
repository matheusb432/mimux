//! The Codex client a hook's conversation shows in. Codex documents a hook's input and working
//! directory but not the process or environment it runs in; Codex 0.167 runs hooks in its shared
//! app-server daemon, whose `TMUX_PANE`, `HC_TERMINAL_ID`, and `PWF_SESSION` are wherever the
//! daemon first started.
//! So a hook's own environment never places its agent: only a Codex terminal client process that
//! shows the conversation does, and a conversation without one, such as a turn that a client of
//! Codex's app-server drives, places nothing.

use std::path::{Path, PathBuf};

use mimux_models::terminal_activity::TerminalPaneId;

/// The variables a Codex process places its agent by.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct ClientEnvironment {
    pub(super) tmux: Option<String>,
    pub(super) tmux_pane: Option<String>,
    pub(super) hc_terminal_socket: Option<String>,
    pub(super) hc_terminal_id: Option<String>,
    pub(super) pwf_session: Option<String>,
}

impl ClientEnvironment {
    /// This process's own.
    pub(super) fn current() -> Self {
        Self {
            tmux: std::env::var("TMUX").ok(),
            tmux_pane: std::env::var("TMUX_PANE").ok(),
            hc_terminal_socket: std::env::var("HC_TERMINAL_SOCKET").ok(),
            hc_terminal_id: std::env::var("HC_TERMINAL_ID").ok(),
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
                "HC_TERMINAL_SOCKET" => &mut environment.hc_terminal_socket,
                "HC_TERMINAL_ID" => &mut environment.hc_terminal_id,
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
            "exec-server",
            "remote-control",
            "mcp-server",
            "mcp",
            "plugin",
            "login",
            "logout",
            "sandbox",
            "debug",
            "apply",
            "a",
            "cloud",
            "completion",
            "features",
            "update",
            "doctor",
            "queue",
            "archive",
            "unarchive",
            "delete",
            "migrate-rollouts",
            "migrate-nfs-db",
        ]) {
            CodexProcessRole::Service
        } else if named(&["exec", "e", "review"]) {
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
    SharedDirectory(Vec<&'a ClientEnvironment>),
    /// No client, as for a turn an app-server client drives, or several that cannot be told
    /// apart.
    Unknown,
}

impl ClientMatch<'_> {
    /// Pane numbers belong to a multiplexer server. Do not compare across sockets or
    /// guess which multiplexer owns a nested terminal.
    pub(super) fn resolve(self, conversation: &str, live: &[(TerminalPaneId, &str)]) -> Self {
        let Self::SharedDirectory(clients) = self else {
            return self;
        };
        let mut server = None;
        let mut candidates = Vec::new();
        let known = live.iter().find(|(_, thread)| *thread == conversation);
        for environment in clients {
            let Some(panes) = super::report_panes(environment) else {
                return Self::Unknown;
            };
            let (tmux, pane) = match (panes.tmux, panes.herdr_core) {
                (Some(pane), None) => (true, pane),
                (None, Some(pane)) => (false, pane),
                _ => return Self::Unknown,
            };
            let socket = (tmux, pane.server_socket);
            if server.get_or_insert(socket.clone()) != &socket {
                return Self::Unknown;
            }
            let matches = match known {
                Some((id, _)) => *id == pane.pane,
                None => !live.iter().any(|(id, _)| *id == pane.pane),
            };
            if matches {
                candidates.push(environment);
            }
        }
        match candidates.as_slice() {
            [client] => Self::Client(client),
            _ => Self::Unknown,
        }
    }
}

/// The client that shows `conversation`: the one whose arguments name it, as `codex resume`'s
/// do, else the candidates in `working_directory`.
pub(super) fn match_client<'a>(
    processes: &'a [CodexProcess],
    conversation: &str,
    working_directory: Option<&Path>,
) -> ClientMatch<'a> {
    let clients = processes
        .iter()
        .filter(|process| process.role() != CodexProcessRole::Service);
    let found = |process: &'a CodexProcess| match process.role() {
        CodexProcessRole::Unattended => ClientMatch::Unattended,
        CodexProcessRole::Interactive | CodexProcessRole::Service => {
            ClientMatch::Client(&process.environment)
        }
    };
    if let Some(named) = clients.clone().find(|process| {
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
    let mut there =
        clients.filter(|process| process.working_directory.as_deref() == Some(working_directory));
    match (there.next(), there.next()) {
        (Some(only), None) => found(only),
        (Some(first), Some(second)) => {
            let mut clients = Vec::new();
            for process in [first, second].into_iter().chain(there) {
                if process.role() != CodexProcessRole::Interactive {
                    return ClientMatch::Unknown;
                }
                clients.push(&process.environment);
            }
            ClientMatch::SharedDirectory(clients)
        }
        _ => ClientMatch::Unknown,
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
                ..ClientEnvironment::default()
            },
        }
    }

    fn pane<'a>(found: &ClientMatch<'a>) -> Option<&'a str> {
        match found {
            ClientMatch::Client(environment) => environment.tmux_pane.as_deref(),
            ClientMatch::Unattended | ClientMatch::Unknown | ClientMatch::SharedDirectory(_) => {
                None
            }
        }
    }

    #[test]
    fn the_daemon_is_never_the_client_so_a_turn_without_a_terminal_client_shows_nowhere() {
        // Its environment is wherever it first started, here another agent's pane.
        let daemon = process(
            &["codex", "app-server", "--listen", "unix://"],
            "/work/quill",
            "%0",
        );
        assert_eq!(
            match_client(
                std::slice::from_ref(&daemon),
                "thread-1",
                Some(Path::new("/work/orchard")),
            ),
            ClientMatch::Unknown
        );
        let client = process(&["codex"], "/work/orchard", "%19");
        let processes = [daemon, client];
        let found = match_client(&processes, "thread-1", Some(Path::new("/work/orchard")));
        assert_eq!(pane(&found), Some("%19"));
    }

    #[test]
    fn a_resumed_client_wins_by_its_conversation_then_the_only_one_in_the_directory() {
        let processes = [
            process(&["codex"], "/work/orchard", "%3"),
            process(&["codex", "resume", "thread-1"], "/work/orchard", "%7"),
        ];
        let found = match_client(&processes, "thread-1", Some(Path::new("/work/orchard")));
        assert_eq!(pane(&found), Some("%7"));
        let found = match_client(
            &processes[..1],
            "thread-2",
            Some(Path::new("/work/orchard")),
        );
        assert_eq!(pane(&found), Some("%3"));
        assert_eq!(
            match_client(&processes[..1], "thread-2", Some(Path::new("/work/quill"))),
            ClientMatch::Unknown
        );
    }

    #[test]
    fn a_resume_picker_shares_a_directory_with_another_live_conversation() {
        let processes = [
            process(&["codex"], "/work/orchard", "%3"),
            process(&["codex", "resume"], "/work/orchard", "%7"),
        ];
        let directory = Some(Path::new("/work/orchard"));
        let live = [(TerminalPaneId::new(3), "thread-1")];
        let first = match_client(&processes, "thread-1", directory).resolve("thread-1", &live);
        let resumed = match_client(&processes, "thread-2", directory).resolve("thread-2", &live);
        assert_eq!(pane(&first), Some("%3"));
        assert_eq!(pane(&resumed), Some("%7"));
    }

    #[test]
    fn a_shared_directory_does_not_move_a_live_thread_or_cross_servers() {
        let mut processes = [
            process(&["codex"], "/work/orchard", "%3"),
            process(&["codex"], "/work/orchard", "%7"),
        ];
        let directory = Some(Path::new("/work/orchard"));
        let live = [
            (TerminalPaneId::new(3), "thread-1"),
            (TerminalPaneId::new(8), "thread-2"),
        ];
        assert_eq!(
            match_client(&processes, "thread-2", directory).resolve("thread-2", &live),
            ClientMatch::Unknown
        );
        processes[1].environment.tmux = Some("/tmp/other,10,0".to_owned());
        assert_eq!(
            match_client(&processes, "thread-1", directory).resolve("thread-1", &live),
            ClientMatch::Unknown
        );
    }

    #[test]
    fn several_clients_in_one_directory_cannot_be_told_apart() {
        let processes = [
            process(&["codex"], "/work/orchard", "%3"),
            process(&["codex"], "/work/orchard", "%7"),
        ];
        assert_eq!(
            match_client(&processes, "thread-1", Some(Path::new("/work/orchard")))
                .resolve("thread-1", &[]),
            ClientMatch::Unknown
        );
        assert_eq!(
            match_client(&processes, "thread-1", None),
            ClientMatch::Unknown
        );
    }

    #[test]
    fn an_unattended_run_reports_nothing() {
        for arguments in [
            &["codex", "exec", "--json", "go"][..],
            &["codex", "e", "go"],
            &["codex", "review", "--uncommitted"],
        ] {
            let processes = [process(arguments, "/work/orchard", "%0")];
            assert_eq!(
                match_client(&processes, "thread-1", Some(Path::new("/work/orchard"))),
                ClientMatch::Unattended,
                "{arguments:?}"
            );
        }
    }

    #[test]
    fn a_command_that_shows_no_conversation_is_never_the_client() {
        for arguments in [
            &["codex", "exec-server"][..],
            &["codex", "remote-control"],
            &["codex", "queue", "thread-1", "next"],
        ] {
            let processes = [process(arguments, "/work/orchard", "%0")];
            assert_eq!(
                match_client(&processes, "thread-1", Some(Path::new("/work/orchard"))),
                ClientMatch::Unknown,
                "{arguments:?}"
            );
        }
    }

    #[test]
    fn a_process_environment_gives_its_panes_and_tasks() {
        let entries = [
            b"HOME=/home/ana".as_slice(),
            b"TMUX=/tmp/tmux-1000/default,10,0",
            b"TMUX_PANE=%19",
            b"HC_TERMINAL_SOCKET=/run/user/1000/herdr-core/default.sock",
            b"HC_TERMINAL_ID=t4",
            b"PWF_SESSION=s1:codex:ORB-12",
            b"broken",
        ];
        assert_eq!(
            ClientEnvironment::from_entries(entries),
            ClientEnvironment {
                tmux: Some("/tmp/tmux-1000/default,10,0".to_owned()),
                tmux_pane: Some("%19".to_owned()),
                hc_terminal_socket: Some("/run/user/1000/herdr-core/default.sock".to_owned()),
                hc_terminal_id: Some("t4".to_owned()),
                pwf_session: Some("s1:codex:ORB-12".to_owned()),
            }
        );
    }
}
