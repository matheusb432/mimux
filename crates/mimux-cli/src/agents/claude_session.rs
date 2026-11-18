//! Whether a Claude Code hook's session runs nested inside another Claude Code session in the same
//! pane, such as a `claude -p` an agent starts from its Bash tool. Claude Code documents that a
//! hook inherits its environment, that it sets `CLAUDE_PID` to its own process ID for hooks, and
//! that the commands it runs carry `CLAUDE_CODE_SESSION_ID`; the pane is the tmux pane or
//! herdr-core terminal the environment names. So a session started from another
//! session's command has an ancestor whose environment names that other session, while a session
//! started in a pane's shell has none; the nested run reports nothing rather than take over the
//! pane's agent.

/// The pane a process's environment places it in: its tmux pane, `TMUX_PANE`, and its herdr-core
/// terminal, `HC_TERMINAL_ID`.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct PaneMarks {
    pub(super) tmux_pane: Option<String>,
    pub(super) hc_terminal_id: Option<String>,
}

impl PaneMarks {
    /// Whether both name the same tmux pane or the same herdr-core terminal.
    fn shares_pane(&self, other: &Self) -> bool {
        let same = |own: &Option<String>, other: &Option<String>| own.is_some() && own == other;
        same(&self.tmux_pane, &other.tmux_pane) || same(&self.hc_terminal_id, &other.hc_terminal_id)
    }
}

/// The Claude Code session an ancestor process ran inside, as its environment names it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct EnclosingSession {
    conversation: String,
    pane: PaneMarks,
}

impl EnclosingSession {
    /// From a process's `NAME=value` entries, as `/proc/<pid>/environ` separates them by NUL;
    /// `None` unless they name a session.
    fn from_entries<'a>(entries: impl IntoIterator<Item = &'a [u8]>) -> Option<Self> {
        let mut conversation = None;
        let mut pane = PaneMarks::default();
        for entry in entries {
            let Some((name, value)) = std::str::from_utf8(entry)
                .ok()
                .and_then(|entry| entry.split_once('='))
            else {
                continue;
            };
            match name {
                "CLAUDE_CODE_SESSION_ID" if !value.is_empty() => {
                    conversation = Some(value.to_owned());
                }
                "TMUX_PANE" => pane.tmux_pane = Some(value.to_owned()),
                "HC_TERMINAL_ID" => pane.hc_terminal_id = Some(value.to_owned()),
                _ => {}
            }
        }
        Some(Self {
            conversation: conversation?,
            pane,
        })
    }

    /// Whether the session `conversation` in `own_pane` runs inside this one: this one is another
    /// session in the same pane.
    fn nests(&self, conversation: &str, own_pane: &PaneMarks) -> bool {
        self.conversation != conversation && self.pane.shares_pane(own_pane)
    }
}

/// Whether the hook's session, `conversation` in `own_pane`, runs nested inside another Claude
/// Code session in that pane. Without a pane, `CLAUDE_PID`, `/proc`, or an ancestor that names a
/// session, it is not.
pub(super) fn runs_nested(conversation: &str, own_pane: &PaneMarks) -> bool {
    if *own_pane == PaneMarks::default() {
        return false;
    }
    enclosing_session().is_some_and(|enclosing| enclosing.nests(conversation, own_pane))
}

/// Bounds the ancestors read above the hook's Claude Code process.
#[cfg(target_os = "linux")]
const ANCESTORS_SCANNED_MAX: usize = 32;
/// The most bytes read from one process's environment or status.
#[cfg(target_os = "linux")]
const PROCESS_TEXT_BYTES_MAX: u64 = 1 << 20;

/// The nearest ancestor of the hook's Claude Code process whose environment names a session.
#[cfg(target_os = "linux")]
fn enclosing_session() -> Option<EnclosingSession> {
    enclosing_session_of(std::env::var("CLAUDE_PID").ok()?.parse().ok()?)
}

/// The nearest ancestor of process `claude` whose environment names a session.
#[cfg(target_os = "linux")]
fn enclosing_session_of(claude: u32) -> Option<EnclosingSession> {
    use std::io::Read as _;

    let read = |pid: u32, name: &str| -> Option<Vec<u8>> {
        let mut bytes = Vec::new();
        std::fs::File::open(format!("/proc/{pid}/{name}"))
            .ok()?
            .take(PROCESS_TEXT_BYTES_MAX)
            .read_to_end(&mut bytes)
            .ok()?;
        Some(bytes)
    };
    let parent = |pid: u32| {
        read(pid, "stat").and_then(|stat| parent_from_stat(&String::from_utf8_lossy(&stat)))
    };
    let mut process = parent(claude)?;
    for _ in 0..ANCESTORS_SCANNED_MAX {
        if process <= 1 {
            return None;
        }
        let enclosing = read(process, "environ").and_then(|environment| {
            EnclosingSession::from_entries(environment.split(|byte| *byte == 0))
        });
        if enclosing.is_some() {
            return enclosing;
        }
        process = parent(process)?;
    }
    None
}

/// No other platform offers `/proc` to read ancestors from.
#[cfg(not(target_os = "linux"))]
const fn enclosing_session() -> Option<EnclosingSession> {
    None
}

/// The parent process ID in a `/proc/<pid>/stat` line, whose command name, in parentheses, may
/// itself hold spaces and parentheses.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn parent_from_stat(stat: &str) -> Option<u32> {
    let (_, after_name) = stat.rsplit_once(')')?;
    after_name.split_whitespace().nth(1)?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enclosing(entries: &[&str]) -> Option<EnclosingSession> {
        EnclosingSession::from_entries(entries.iter().map(|entry| entry.as_bytes()))
    }

    fn tmux(pane: &str) -> PaneMarks {
        PaneMarks {
            tmux_pane: Some(pane.to_owned()),
            hc_terminal_id: None,
        }
    }

    fn herdr_core(terminal: &str) -> PaneMarks {
        PaneMarks {
            tmux_pane: None,
            hc_terminal_id: Some(terminal.to_owned()),
        }
    }

    #[test]
    fn only_an_environment_naming_a_session_encloses_one() {
        assert_eq!(enclosing(&["HOME=/home/ana", "TMUX_PANE=%3"]), None);
        assert_eq!(
            enclosing(&["CLAUDE_CODE_SESSION_ID=", "TMUX_PANE=%3"]),
            None
        );
        assert_eq!(
            enclosing(&["CLAUDE_CODE_SESSION_ID=outer", "TMUX_PANE=%3", "broken"]),
            Some(EnclosingSession {
                conversation: "outer".to_owned(),
                pane: tmux("%3"),
            })
        );
    }

    #[test]
    fn a_session_nests_only_inside_another_session_in_its_own_pane() {
        let outer = enclosing(&["CLAUDE_CODE_SESSION_ID=outer", "TMUX_PANE=%3"]).unwrap();
        assert!(outer.nests("inner", &tmux("%3")));
        assert!(!outer.nests("inner", &tmux("%7")), "another pane's session");
        assert!(!outer.nests("outer", &tmux("%3")), "the session itself");
        assert!(!outer.nests("inner", &herdr_core("t3")));
        let paneless = enclosing(&["CLAUDE_CODE_SESSION_ID=outer"]).unwrap();
        assert!(!paneless.nests("inner", &tmux("%3")));
        assert!(!paneless.nests("inner", &PaneMarks::default()));
        let terminal = enclosing(&["CLAUDE_CODE_SESSION_ID=outer", "HC_TERMINAL_ID=t3"]).unwrap();
        assert!(terminal.nests("inner", &herdr_core("t3")));
        assert!(!terminal.nests("inner", &herdr_core("t4")));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn the_nearest_ancestor_naming_a_session_encloses_a_process() {
        use std::io::BufRead as _;

        let mut shell = std::process::Command::new("sh")
            .args(["-c", "sleep 30 & echo $!; wait"])
            .env("CLAUDE_CODE_SESSION_ID", "outer")
            .env("TMUX_PANE", "%9")
            .env_remove("HC_TERMINAL_ID")
            .stdout(std::process::Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        std::io::BufReader::new(shell.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let child: u32 = line.trim().parse().unwrap();
        let found = enclosing_session_of(child);
        let _ = std::process::Command::new("kill")
            .arg(child.to_string())
            .status();
        let _ = shell.wait();
        assert_eq!(
            found,
            Some(EnclosingSession {
                conversation: "outer".to_owned(),
                pane: tmux("%9"),
            })
        );
    }

    #[test]
    fn the_parent_follows_the_last_parenthesis_of_the_command_name() {
        assert_eq!(
            parent_from_stat("4242 (claude) S 4100 4242 4100 0 -1"),
            Some(4100)
        );
        assert_eq!(
            parent_from_stat("4242 (odd) name (x)) R 77 4242 77 0 -1"),
            Some(77)
        );
        assert_eq!(parent_from_stat("garbage"), None);
    }
}
