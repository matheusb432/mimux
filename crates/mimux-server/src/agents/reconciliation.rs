//! Reconciles the registry with what the harnesses record of the processes that run agents:
//! a startup registers the Claude Code sessions that ran while the server was down, and each
//! pane scan ends the threads whose process is gone. The records are read off the registry's
//! lock, on a blocking thread.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use mimux_infra::agent_processes::{
    self, ClaudeSessionFile, claude_process_environment, codex_thread_liveness, process_liveness,
};
use mimux_models::agents::{
    AgentHarness, AgentProcessLiveness, AgentThreadKey, ClaudeHome, ClaudeLiveSession,
};
use mimux_wire::agents::session_environment;

use super::{AgentMonitor, inspect_panes, now};

impl AgentMonitor {
    /// Registers the running Claude Code sessions in this machine's tmux panes that no report and
    /// no stored thread named, as sessions that ran while the server was down. A startup runs it
    /// once, after restoring the stored threads and replaying the spool, before serving; it
    /// inspects panes only when such a session runs.
    pub(crate) async fn recover_sessions(&self) {
        let (Some(tmux), Some(socket)) = (&self.0.tmux, &self.0.tmux_socket) else {
            return;
        };
        let (_, homes) = self.live_threads_with_claude_homes();
        let socket = socket.clone();
        let sessions =
            match tokio::task::spawn_blocking(move || running_sessions(&homes, &socket)).await {
                Ok(sessions) => sessions,
                Err(error) => {
                    tracing::warn!(%error, "reading Claude Code sessions stopped");
                    return;
                }
            };
        let mut unknown = Vec::new();
        for session in sessions {
            let thread = AgentThreadKey {
                harness: AgentHarness::ClaudeCode,
                conversation: session.conversation.clone(),
            };
            let known = self.lock().registry.knows(&thread);
            if !known && !self.is_stored(&thread).await {
                unknown.push(session);
            }
        }
        if unknown.is_empty() {
            return;
        }
        let Some(panes) = inspect_panes(tmux).await else {
            return;
        };
        let mut state = self.lock();
        let recovered = unknown
            .into_iter()
            .map(|session| {
                state
                    .registry
                    .recover_claude_session(session, &panes, now())
            })
            .filter(|registered| *registered)
            .count();
        if recovered > 0 {
            tracing::info!(recovered, "registered running Claude Code sessions");
            self.mark_dirty();
            self.publish(&state);
        }
    }

    /// Whether each live thread's process runs, as its harness's records say; a thread its
    /// records say nothing of is absent.
    pub(super) async fn thread_processes(&self) -> HashMap<AgentThreadKey, AgentProcessLiveness> {
        let (threads, claude_homes) = self.live_threads_with_claude_homes();
        if threads.is_empty() {
            return HashMap::new();
        }
        let codex_homes = self.0.homes.codex.clone();
        let checked = tokio::task::spawn_blocking(move || {
            thread_processes(&threads, &claude_homes, &codex_homes)
        })
        .await;
        checked.unwrap_or_else(|error| {
            tracing::warn!(%error, "checking agents' processes stopped");
            HashMap::new()
        })
    }

    /// The live threads, and the Claude homes to find their sessions in: the configured ones and
    /// those the threads run under.
    fn live_threads_with_claude_homes(&self) -> (Vec<AgentThreadKey>, Vec<ClaudeHome>) {
        let mut homes = self.0.homes.claude.clone();
        let state = self.lock();
        let threads = state
            .registry
            .live_threads()
            .map(|(thread, home)| {
                if let Some(home) = home
                    && !homes.contains(home)
                {
                    homes.push(home.clone());
                }
                thread.clone()
            })
            .collect();
        (threads, homes)
    }
}

/// The sessions of `homes` whose process runs on the tmux server at `socket`, as its hooks
/// would report them.
fn running_sessions(homes: &[ClaudeHome], socket: &Path) -> Vec<ClaudeLiveSession> {
    agent_processes::read_claude_sessions(homes)
        .into_iter()
        .filter_map(|file| {
            let pane = file.pane?;
            if process_liveness(file.process) != AgentProcessLiveness::Running {
                return None;
            }
            let environment = claude_process_environment(file.process.pid)?;
            let tmux_socket = environment
                .tmux
                .as_deref()
                .and_then(session_environment::tmux_socket_path)?;
            (Path::new(tmux_socket) == socket).then(|| ClaudeLiveSession {
                conversation: file.conversation,
                pane,
                status: file.status,
                status_changed_at: file.status_changed_at,
                working_directory: file.working_directory,
                claude_home: environment
                    .claude_config_dir
                    .as_deref()
                    .and_then(session_environment::claude_home),
            })
        })
        .collect()
}

/// What the session files in `claude_homes` and the writer locks in `codex_homes` say of each of
/// `threads`' processes.
fn thread_processes(
    threads: &[AgentThreadKey],
    claude_homes: &[ClaudeHome],
    codex_homes: &[PathBuf],
) -> HashMap<AgentThreadKey, AgentProcessLiveness> {
    let of = |harness| {
        threads
            .iter()
            .filter(move |thread| thread.harness == harness)
            .map(|thread| &thread.conversation)
    };
    let mut processes = HashMap::new();
    if of(AgentHarness::ClaudeCode).next().is_some() {
        let mut records: HashMap<_, Vec<_>> = HashMap::new();
        let files = agent_processes::read_claude_sessions(claude_homes);
        for ClaudeSessionFile {
            conversation,
            process,
            ..
        } in files
        {
            let thread = AgentThreadKey {
                harness: AgentHarness::ClaudeCode,
                conversation,
            };
            if threads.contains(&thread) {
                records
                    .entry(thread)
                    .or_default()
                    .push(process_liveness(process));
            }
        }
        processes.extend(
            records
                .into_iter()
                .map(|(thread, records)| (thread, AgentProcessLiveness::combined(records))),
        );
    }
    if of(AgentHarness::Codex).next().is_some() {
        processes.extend(
            codex_thread_liveness(codex_homes, of(AgentHarness::Codex))
                .into_iter()
                .map(|(conversation, liveness)| {
                    (
                        AgentThreadKey {
                            harness: AgentHarness::Codex,
                            conversation,
                        },
                        liveness,
                    )
                }),
        );
    }
    processes
}
