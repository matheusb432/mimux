//! The commands and MCP servers `install` registers, and how an entry is recognized as one of
//! them whether `install` wrote it or the user's own configuration did, such as through an
//! absolute path or with its errors silenced.

use std::{ffi::OsStr, path::Path};

const MIMUX_PROGRAM: &str = "mimux";
const PWF_MCP_PROGRAM: &str = "pwf-mcp";
const PORT_OPTION: &str = "--port";
const CODEX_REPORT_FLAG: &str = "--codex";
/// Shell words after a report that only silence it or keep its failure from failing the hook.
const SILENCING_WORDS: [&str; 8] = [
    ">/dev/null",
    "1>/dev/null",
    "2>/dev/null",
    "&>/dev/null",
    "2>&1",
    "||",
    "true",
    ":",
];

/// The harness whose hook input a `mimux agents report` command reads.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ReportHarness {
    ClaudeCode,
    Codex,
}

impl ReportHarness {
    pub(super) const fn command(self) -> &'static str {
        match self {
            Self::ClaudeCode => "mimux agents report",
            Self::Codex => "mimux agents report --codex",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum McpServer {
    Mimux,
    Pwf,
}

/// The optional MCP server programs this computer has, so `install` adds no entry that cannot
/// start.
#[derive(Clone, Copy, Debug)]
pub(super) struct InstalledPrograms {
    pub(super) pwf_mcp: bool,
}

impl InstalledPrograms {
    pub(super) fn on_path(search_path: Option<&OsStr>) -> Self {
        let file_name = format!("{PWF_MCP_PROGRAM}{}", std::env::consts::EXE_SUFFIX);
        Self {
            pwf_mcp: search_path.is_some_and(|search_path| {
                std::env::split_paths(search_path)
                    .any(|directory| directory.join(&file_name).is_file())
            }),
        }
    }

    pub(super) const fn has(self, server: McpServer) -> bool {
        match server {
            McpServer::Mimux => true,
            McpServer::Pwf => self.pwf_mcp,
        }
    }
}

/// An MCP server as `install` registers it.
#[derive(Debug)]
pub(super) struct McpServerEntry {
    pub(super) server: McpServer,
    pub(super) name: &'static str,
    pub(super) command: &'static str,
    pub(super) arguments: &'static [&'static str],
    /// The variables Codex forwards to it; the Registration sections of `docs/agents/mcp.md` and
    /// `docs/agents/tasks/mcp.md` say why.
    pub(super) codex_environment: &'static [&'static str],
}

pub(super) const MCP_SERVERS: [McpServerEntry; 2] = [
    McpServerEntry {
        server: McpServer::Mimux,
        name: "mimux",
        command: MIMUX_PROGRAM,
        arguments: &["mcp"],
        codex_environment: &[
            "MIMUX_PORT",
            "MIMUX_CONFIG",
            "MIMUX_DATABASE_PATH",
            "MIMUX_RUNTIME_DIR",
            "XDG_CONFIG_HOME",
            "XDG_DATA_HOME",
            "XDG_STATE_HOME",
            "XDG_RUNTIME_DIR",
            "DBUS_SESSION_BUS_ADDRESS",
            "TMUX",
            "TMUX_PANE",
            "HC_TERMINAL_SOCKET",
            "HC_TERMINAL_ID",
            "PWF_SESSION",
        ],
    },
    McpServerEntry {
        server: McpServer::Pwf,
        name: "pwf",
        command: PWF_MCP_PROGRAM,
        arguments: &[],
        codex_environment: &[
            "PWF_SESSION",
            "CODEX_HOME",
            "MIMUX_PORT",
            "MIMUX_CONFIG",
            "MIMUX_RUNTIME_DIR",
            "XDG_RUNTIME_DIR",
            "XDG_CONFIG_HOME",
        ],
    },
];

/// The harness a hook command reports for, when it runs `mimux agents report` alone.
pub(super) fn report_harness(command: &str) -> Option<ReportHarness> {
    let words: Vec<&str> = command.split_whitespace().map(unquote).collect();
    let [agents, report, flags @ ..] = mimux_arguments(&words)? else {
        return None;
    };
    if (*agents, *report) != ("agents", "report") {
        return None;
    }
    let mut harness = ReportHarness::ClaudeCode;
    for (index, flag) in flags.iter().enumerate() {
        match *flag {
            CODEX_REPORT_FLAG => harness = ReportHarness::Codex,
            _ if flags[index..]
                .iter()
                .all(|word| SILENCING_WORDS.contains(word)) =>
            {
                break;
            }
            _ => return None,
        }
    }
    Some(harness)
}

/// The server an MCP entry runs, from its command and arguments.
pub(super) fn mcp_server(command: &str, arguments: &[&str]) -> Option<McpServer> {
    let words: Vec<&str> = command
        .split_whitespace()
        .chain(arguments.iter().copied())
        .collect();
    match words.first().map(|program| program_name(program)) {
        Some(PWF_MCP_PROGRAM) => Some(McpServer::Pwf),
        Some(MIMUX_PROGRAM) => (mimux_arguments(&words)? == ["mcp"]).then_some(McpServer::Mimux),
        _ => None,
    }
}

/// The words after a `mimux` program and its `--port` options.
fn mimux_arguments<'a>(words: &'a [&'a str]) -> Option<&'a [&'a str]> {
    let (program, mut rest) = words.split_first()?;
    if program_name(program) != MIMUX_PROGRAM {
        return None;
    }
    loop {
        match rest {
            [PORT_OPTION, _, tail @ ..] => rest = tail,
            [option, tail @ ..]
                if option
                    .strip_prefix(PORT_OPTION)
                    .is_some_and(|value| value.starts_with('=')) =>
            {
                rest = tail;
            }
            _ => return Some(rest),
        }
    }
}

fn program_name(program: &str) -> &str {
    Path::new(program)
        .file_name()
        .and_then(OsStr::to_str)
        .unwrap_or(program)
}

fn unquote(word: &str) -> &str {
    ['"', '\'']
        .into_iter()
        .find_map(|quote| word.strip_prefix(quote)?.strip_suffix(quote))
        .unwrap_or(word)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_command_is_recognized_as_written_or_as_a_configuration_repository_writes_it() {
        for (command, harness) in [
            ("mimux agents report", Some(ReportHarness::ClaudeCode)),
            ("mimux agents report --codex", Some(ReportHarness::Codex)),
            (
                "\"$HOME/.local/bin/mimux\" --port 7700 agents report --codex 2>/dev/null || true",
                Some(ReportHarness::Codex),
            ),
            (
                "/usr/bin/mimux --port=7700 agents report",
                Some(ReportHarness::ClaudeCode),
            ),
            ("mimux agents report --status-line", None),
            ("cat | mimux agents report --status-line", None),
            ("mimux agents report; rm -rf build", None),
            ("mimux agents reports", None),
            ("mimux-dev agents report", None),
            ("/opt/bin/notify --event stop", None),
        ] {
            assert_eq!(report_harness(command), harness, "{command}");
        }
    }

    #[test]
    fn pwf_is_installed_once_its_program_is_in_a_directory_of_the_search_path() {
        let directory = tempfile::tempdir().unwrap();
        let search_path =
            std::env::join_paths([Path::new("/nonexistent"), directory.path()]).unwrap();
        let installed = || InstalledPrograms::on_path(Some(&search_path)).pwf_mcp;

        assert!(!installed());
        let program = format!("pwf-mcp{}", std::env::consts::EXE_SUFFIX);
        std::fs::write(directory.path().join(program), "").unwrap();
        assert!(installed());
        assert!(!InstalledPrograms::on_path(None).pwf_mcp);
    }

    #[test]
    fn an_mcp_entry_is_recognized_by_its_program_and_arguments_under_any_name() {
        for (command, arguments, server) in [
            ("mimux", &["mcp"][..], Some(McpServer::Mimux)),
            (
                "/opt/bin/mimux",
                &["--port", "7700", "mcp"][..],
                Some(McpServer::Mimux),
            ),
            ("mimux mcp", &[][..], Some(McpServer::Mimux)),
            ("pwf-mcp", &[][..], Some(McpServer::Pwf)),
            ("mimux", &["agents", "report"][..], None),
            ("heron", &["mcp"][..], None),
            ("", &[][..], None),
        ] {
            assert_eq!(
                mcp_server(command, arguments),
                server,
                "{command} {arguments:?}"
            );
        }
    }
}
