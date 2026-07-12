//! `sapp-serve hook <event>` — the Claude Code hook entry point. Reads the
//! event JSON Claude pipes to stdin plus `$ZELLIJ_SESSION_NAME`, parses it into
//! a tracking command, and dispatches through the [`HookMediator`]. It NEVER
//! fails loudly: any error is swallowed (the process always exits 0) — a hook
//! that blocks the agent's turn, or prints to stdout (which Claude injects into
//! context on `SessionStart`), would defeat the whole feature.
//!
//! This module is a thin imperative shell: the payload → command parse is the
//! pure [`command_for`] seam; the store transitions, identity refresh, and
//! pruning live in the `application` tracking slices behind the mediator.

use std::io::Read;

use application::tracking::{
    identity::HookIdentity, record_end::RecordSessionEnd, record_start::RecordSessionStart,
    record_stop::RecordStop,
};
use cqrsy::Sender;

use crate::{
    cli::HookEvent,
    state::{HookDeps, HookMediator},
};

/// A parsed hook event ready to dispatch — one variant per tracking command.
enum HookCommand {
    Start(RecordSessionStart),
    Stop(RecordStop),
    End(RecordSessionEnd),
}

/// Parse a hook payload into its tracking command. `None` on malformed JSON —
/// the silent no-op guarantee: a garbled payload writes nothing to the store.
/// The identity (`session_id`/`transcript_path`) rides on every event; the
/// `SessionStart` extras (`cwd`, `source`) default exactly as before.
fn command_for(event: HookEvent, session: &str, body: &str) -> Option<HookCommand> {
    let payload: serde_json::Value = serde_json::from_str(body).ok()?;
    let identity = HookIdentity {
        session_id: payload["session_id"].as_str().map(str::to_string),
        transcript_path: payload["transcript_path"].as_str().map(str::to_string),
    };
    let session = session.to_string();
    Some(match event {
        HookEvent::SessionStart => HookCommand::Start(RecordSessionStart {
            session,
            cwd: payload["cwd"].as_str().unwrap_or_default().to_string(),
            source: payload["source"].as_str().unwrap_or("startup").to_string(),
            identity,
        }),
        HookEvent::Stop => HookCommand::Stop(RecordStop { session, identity }),
        HookEvent::SessionEnd => HookCommand::End(RecordSessionEnd { session, identity }),
    })
}

/// Testable core: parse `body` and dispatch through `mediator`, swallowing any
/// handler error. Malformed JSON is a silent no-op (nothing sent, nothing
/// written).
fn run_hook_with(mediator: &HookMediator, event: HookEvent, session: &str, body: &str) {
    let Some(cmd) = command_for(event, session, body) else {
        return;
    };
    let _ = match cmd {
        HookCommand::Start(c) => mediator.send_now(c),
        HookCommand::Stop(c) => mediator.send_now(c),
        HookCommand::End(c) => mediator.send_now(c),
    };
}

/// Real entry point (wired from `main.rs`): reads `stdin` fully, resolves
/// `$ZELLIJ_SESSION_NAME` and the XDG state path, and no-ops silently if
/// either is unavailable — a hook that can't identify its session, or has
/// nowhere to write, has nothing useful to do.
pub fn run_hook(event: HookEvent, mut stdin: impl Read) {
    let Ok(session) = std::env::var("ZELLIJ_SESSION_NAME") else {
        return;
    };
    let mut body = String::new();
    if stdin.read_to_string(&mut body).is_err() {
        return;
    }
    let Ok(cwd) = std::env::current_dir() else {
        return;
    };
    let roots = crate::paths::resolve_roots(
        false,
        None,
        |k| std::env::var(k).ok(),
        cfg!(debug_assertions),
        &cwd,
        infra::agents_file::real_state_root(),
        infra::tab_profiles_file::real_config_root(),
    );
    let state_path = infra::agents_file::state_path_in(&roots.state_root);
    let mediator = HookMediator::new(&HookDeps::new(
        state_path,
        infra::claude_registry::default_dir(),
    ));
    run_hook_with(&mediator, event, &session, &body);
}

#[cfg(test)]
mod tests {
    use domain::tracking::AgentStatus;
    use infra::agents_file;
    use tempfile::tempdir;

    use super::*;

    #[test]
    fn parses_session_start_with_cwd_source_and_identity() {
        let cmd = command_for(
            HookEvent::SessionStart,
            "cfg",
            r#"{"cwd":"/repo","source":"resume","session_id":"abc-123",
                "transcript_path":"/p/abc-123.jsonl"}"#,
        )
        .unwrap();
        let HookCommand::Start(c) = cmd else {
            panic!("expected Start")
        };
        assert_eq!(c.session, "cfg");
        assert_eq!(c.cwd, "/repo");
        assert_eq!(c.source, "resume");
        assert_eq!(c.identity.session_id.as_deref(), Some("abc-123"));
        assert_eq!(
            c.identity.transcript_path.as_deref(),
            Some("/p/abc-123.jsonl")
        );
    }

    #[test]
    fn session_start_defaults_missing_cwd_and_source() {
        let cmd = command_for(HookEvent::SessionStart, "cfg", "{}").unwrap();
        let HookCommand::Start(c) = cmd else {
            panic!("expected Start")
        };
        assert_eq!(c.cwd, "");
        assert_eq!(c.source, "startup");
    }

    #[test]
    fn parses_stop_and_session_end() {
        assert!(matches!(
            command_for(HookEvent::Stop, "cfg", r#"{"session_id":"x"}"#),
            Some(HookCommand::Stop(_))
        ));
        assert!(matches!(
            command_for(HookEvent::SessionEnd, "cfg", r#"{"reason":"other"}"#),
            Some(HookCommand::End(_))
        ));
    }

    #[test]
    fn malformed_json_parses_to_nothing() {
        assert!(command_for(HookEvent::SessionStart, "cfg", "not json").is_none());
    }

    #[test]
    fn dispatch_writes_a_running_record_to_the_store() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("agents.json");
        let mediator = HookMediator::new(&HookDeps::new(path.clone(), None));
        run_hook_with(
            &mediator,
            HookEvent::SessionStart,
            "cfg",
            r#"{"cwd":"/repo","source":"startup"}"#,
        );
        let r = agents_file::load(&path).sessions.remove("cfg").unwrap();
        assert_eq!(r.cwd, "/repo");
        assert_eq!(r.status, AgentStatus::Running);
    }

    #[test]
    fn malformed_stdin_writes_nothing() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("agents.json");
        let mediator = HookMediator::new(&HookDeps::new(path.clone(), None));
        run_hook_with(&mediator, HookEvent::SessionStart, "cfg", "not json");
        assert!(!path.exists());
    }
}
