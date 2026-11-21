//! What the harnesses record of the processes that run this machine's agents: Claude Code's
//! session files and Codex's thread writer locks. Neither is documented, so every read is
//! tolerant: a record that does not decode is skipped, and one that cannot be read says nothing.
//! Only Linux exposes the processes and locks these checks read; elsewhere they find nothing.

use std::path::PathBuf;

use mimux_models::{
    agents::{AgentHarness, ClaudeHome},
    claude_usage::ClaudeAccount,
};

mod claude_sessions;
mod codex_locks;
mod processes;

pub use claude_sessions::{ClaudeSessionFile, read_claude_sessions};
pub use codex_locks::codex_thread_liveness;
pub use processes::{
    AgentProcess, ClaudeProcessEnvironment, claude_process_environment, process_liveness,
};

const CODEX_DEFAULT_HOME_NAME: &str = ".codex";

/// The homes where this machine's harnesses keep their records, besides the Claude homes that
/// threads report.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AgentHomes {
    /// Claude homes whose sessions directory lists their running sessions.
    pub claude: Vec<ClaudeHome>,
    /// Codex homes whose thread writer locks tell which threads a process holds.
    pub codex: Vec<PathBuf>,
}

/// `CODEX_HOME` when it is absolute, else `~/.codex`.
#[must_use]
pub fn default_codex_home() -> Option<PathBuf> {
    std::env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .filter(|home| home.is_absolute())
        .or_else(|| dirs::home_dir().map(|home| home.join(CODEX_DEFAULT_HOME_NAME)))
}

impl AgentHomes {
    /// The default Claude home, `CODEX_HOME` or the default Codex home, and `accounts`' homes.
    #[must_use]
    pub fn configured(accounts: &[ClaudeAccount]) -> Self {
        let codex_default = default_codex_home();
        let mut homes = Self {
            claude: crate::claude_usage::default_claude_home()
                .into_iter()
                .collect(),
            codex: codex_default.into_iter().collect(),
        };
        for account in accounts {
            let home = &account.home;
            match account.harness {
                AgentHarness::ClaudeCode if !homes.claude.contains(home) => {
                    homes.claude.push(home.clone());
                }
                AgentHarness::Codex if !homes.codex.iter().any(|codex| codex == home.as_ref()) => {
                    homes.codex.push(PathBuf::from(home.as_ref()));
                }
                AgentHarness::ClaudeCode | AgentHarness::Codex => {}
            }
        }
        homes
    }
}
