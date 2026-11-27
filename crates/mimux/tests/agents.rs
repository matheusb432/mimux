//! `mimux agents wait` and `mimux agents quiet` against an isolated server, whose agents report as
//! Claude Code hooks in private tmux panes would.

use std::{process::Output, thread, time::Duration};

use serde_json::{Value, json};

use crate::support::{Fixture, TestResult, TmuxServer, eventually};

/// Bounds each step's wait for the server to apply a report.
const STEP_WAIT_MAX: Duration = Duration::from_secs(15);
/// How long a wait runs before the test changes the agent it waits on.
const WAIT_STARTED_DELAY: Duration = Duration::from_millis(500);
const TIMEOUT_EXIT_CODE: i32 = 3;
const NOT_FOUND_EXIT_CODE: i32 = 6;
const NOT_QUIET_EXIT_CODE: i32 = 3;

/// The agent of `conversation` in a new session named `session`, reported the way its Claude
/// Code hooks would.
struct Agent<'a> {
    fixture: &'a Fixture,
    tmux: &'a TmuxServer,
    conversation: &'static str,
    pane: String,
}

/// Starts `session` with a command in the foreground of its pane, as Claude Code keeps one, and
/// returns its pane.
fn start_session(fixture: &Fixture, tmux: &TmuxServer, session: &str) -> TestResult<String> {
    let started = fixture.mimux(
        tmux.server.port,
        &[
            "terminal",
            "run",
            "--scratch",
            session,
            "--json",
            "--",
            "exec",
            "sleep",
            "600",
        ],
    )?;
    let started: Value = serde_json::from_slice(&started.stdout)?;
    assert_eq!(started["session_name"], session, "{started}");
    Ok(started["pane_id"]
        .as_str()
        .ok_or("terminal run named no pane")?
        .to_owned())
}

impl<'a> Agent<'a> {
    /// Starts `session` and reports the conversation's start and first prompt in its pane.
    fn start(
        fixture: &'a Fixture,
        tmux: &'a TmuxServer,
        session: &str,
        conversation: &'static str,
    ) -> TestResult<Self> {
        let agent = Self {
            fixture,
            tmux,
            conversation,
            pane: start_session(fixture, tmux, session)?,
        };
        agent.report("SessionStart")?;
        agent.report("UserPromptSubmit")?;
        Ok(agent)
    }

    fn report(&self, event: &str) -> TestResult {
        let input = json!({"session_id": self.conversation, "hook_event_name": event}).to_string();
        let output = self.fixture.mimux_in_pane(
            self.tmux,
            &self.pane,
            &["agents", "report"],
            input.as_bytes(),
        )?;
        if !output.status.success() || !output.stderr.is_empty() {
            return Err(format!("reporting {event} failed: {output:?}").into());
        }
        Ok(())
    }
}

/// Runs `mimux agents wait` with `arguments` to its end.
fn wait(fixture: &Fixture, tmux: &TmuxServer, arguments: &[&str]) -> TestResult<Output> {
    fixture.mimux(tmux.server.port, &[&["agents", "wait"], arguments].concat())
}

/// Starts `mimux agents wait` with `arguments`, checks it still runs a while later, then runs
/// `change` and returns the wait's output.
fn wait_through(
    fixture: &Fixture,
    tmux: &TmuxServer,
    arguments: &[&str],
    change: impl FnOnce() -> TestResult,
) -> TestResult<Output> {
    let mut waiting = fixture.spawn_mimux(
        tmux.server.port,
        &[&["agents", "wait", "--timeout-seconds", "60"], arguments].concat(),
    )?;
    thread::sleep(WAIT_STARTED_DELAY);
    assert!(
        waiting.is_running()?,
        "the wait returned before the change: {:?}",
        waiting.output_within(STEP_WAIT_MAX)?
    );
    change()?;
    waiting.output_within(STEP_WAIT_MAX)
}

/// Waits until a one-second wait on `work` times out on its agent working, and returns its
/// output.
fn timed_out_working(fixture: &Fixture, tmux: &TmuxServer) -> TestResult<Output> {
    eventually(STEP_WAIT_MAX, || {
        let output = wait(
            fixture,
            tmux,
            &["--session", "work", "--timeout-seconds", "1"],
        )?;
        let report: Value = serde_json::from_slice(&output.stdout)?;
        Ok((report["sessions"][0]["agents"][0]["state"] == "working").then_some(output))
    })
}

/// The wait's report, after checking it exited with `code`.
fn report(output: &Output, code: i32) -> TestResult<Value> {
    assert_eq!(output.status.code(), Some(code), "{output:?}");
    Ok(serde_json::from_slice(&output.stdout)?)
}

/// The only agent of `session` in a wait's report.
fn session_agent<'a>(report: &'a Value, session: &str) -> TestResult<&'a Value> {
    let agents = &report["sessions"]
        .as_array()
        .and_then(|sessions| sessions.iter().find(|entry| entry["session"] == session))
        .ok_or_else(|| format!("the report lists no session {session}: {report}"))?["agents"];
    assert_eq!(agents.as_array().map(Vec::len), Some(1), "{report}");
    Ok(&agents[0])
}

fn token(agent: &Value) -> TestResult<String> {
    Ok(agent["token"]
        .as_str()
        .ok_or("the agent has no token")?
        .to_owned())
}

#[test]
fn waits_end_on_a_settled_agent_an_ended_thread_or_the_timeout() -> TestResult {
    let fixture = Fixture::new()?;
    let Some(tmux) = fixture.start_tmux_server()? else {
        return Ok(());
    };
    let agent = Agent::start(&fixture, &tmux, "work", "c-wait")?;
    let wait_work = ["--session", "work"];

    let timed_out = report(&timed_out_working(&fixture, &tmux)?, TIMEOUT_EXIT_CODE)?;
    assert_eq!(timed_out["schema_version"], 1);
    assert_eq!(timed_out["outcome"], "timed_out");
    let working = session_agent(&timed_out, "work")?;
    assert_eq!(working["harness"], "claude");
    assert_eq!(working["conversation"], "c-wait");
    assert_eq!(working["pane"], agent.pane.as_str());

    let finished = report(
        &wait_through(&fixture, &tmux, &wait_work, || agent.report("Stop"))?,
        0,
    )?;
    assert_eq!(finished["outcome"], "settled");
    assert_eq!(session_agent(&finished, "work")?["state"], "done");

    let already = report(&wait(&fixture, &tmux, &wait_work)?, 0)?;
    assert_eq!(already["outcome"], "settled");
    assert_eq!(session_agent(&already, "work")?["state"], "done");

    agent.report("UserPromptSubmit")?;
    timed_out_working(&fixture, &tmux)?;
    let ended = report(
        &wait_through(&fixture, &tmux, &wait_work, || agent.report("SessionEnd"))?,
        0,
    )?;
    assert_eq!(ended["outcome"], "ended");
    assert_eq!(session_agent(&ended, "work")?["state"], "ended");
    Ok(())
}

#[test]
fn seen_agents_keep_the_wait_until_another_settles_or_they_change() -> TestResult {
    let fixture = Fixture::new()?;
    let Some(tmux) = fixture.start_tmux_server()? else {
        return Ok(());
    };
    let work = Agent::start(&fixture, &tmux, "work", "c-work")?;
    let other = Agent::start(&fixture, &tmux, "other", "c-other")?;
    work.report("Stop")?;
    let both = ["--session", "work", "other"];

    let unknown = wait(&fixture, &tmux, &["--session", "work", "missing"])?;
    assert_eq!(
        unknown.status.code(),
        Some(NOT_FOUND_EXIT_CODE),
        "{unknown:?}"
    );

    let settled = report(&wait(&fixture, &tmux, &both)?, 0)?;
    assert_eq!(session_agent(&settled, "work")?["state"], "done");
    let work_done = token(session_agent(&settled, "work")?)?;

    let other_finished = report(
        &wait_through(
            &fixture,
            &tmux,
            &[&both[..], &["--seen", &work_done]].concat(),
            || other.report("Stop"),
        )?,
        0,
    )?;
    assert_eq!(other_finished["outcome"], "settled");
    assert_eq!(session_agent(&other_finished, "other")?["state"], "done");
    assert_eq!(token(session_agent(&other_finished, "work")?)?, work_done);
    let other_done = token(session_agent(&other_finished, "other")?)?;

    work.report("UserPromptSubmit")?;
    work.report("Stop")?;
    let work_again = report(
        &wait(
            &fixture,
            &tmux,
            &[&both[..], &["--seen", &work_done, "--seen", &other_done]].concat(),
        )?,
        0,
    )?;
    assert_eq!(work_again["outcome"], "settled");
    assert_ne!(token(session_agent(&work_again, "work")?)?, work_done);
    Ok(())
}

#[test]
fn a_wait_ends_when_a_watched_session_goes_away_before_its_agent_starts() -> TestResult {
    let fixture = Fixture::new()?;
    let Some(tmux) = fixture.start_tmux_server()? else {
        return Ok(());
    };
    start_session(&fixture, &tmux, "work")?;
    start_session(&fixture, &tmux, "other")?;

    let gone = report(
        &wait_through(&fixture, &tmux, &["--session", "work", "other"], || {
            let deleted = fixture.mimux(tmux.server.port, &["terminal", "delete", "work"])?;
            assert!(deleted.status.success(), "{deleted:?}");
            Ok(())
        })?,
        0,
    )?;
    assert_eq!(gone["outcome"], "ended");
    assert_eq!(
        gone["sessions"],
        json!([
            {"session": "work", "running": false, "agents": []},
            {"session": "other", "running": true, "agents": []},
        ])
    );
    Ok(())
}

/// Runs `mimux agents quiet --minutes 1` to its end.
fn quiet(fixture: &Fixture, tmux: &TmuxServer) -> TestResult<Output> {
    fixture.mimux(tmux.server.port, &["agents", "quiet", "--minutes", "1"])
}

/// Waits until `mimux agents quiet` counts `working` agents working, and returns its output.
fn quiet_counting(fixture: &Fixture, tmux: &TmuxServer, working: u64) -> TestResult<Output> {
    eventually(STEP_WAIT_MAX, || {
        let output = quiet(fixture, tmux)?;
        let report: Value = serde_json::from_slice(&output.stdout)?;
        Ok((report["agents_working"] == working).then_some(output))
    })
}

#[test]
fn quiet_holds_while_an_agent_works_and_until_its_rest_passes() -> TestResult {
    let fixture = Fixture::new()?;
    let Some(tmux) = fixture.start_tmux_server()? else {
        return Ok(());
    };

    let without_agents = report(&quiet(&fixture, &tmux)?, 0)?;
    assert_eq!(without_agents["schema_version"], 1);
    assert_eq!(without_agents["quiet"], true);
    assert_eq!(without_agents["last_active_at"], Value::Null);

    let agent = Agent::start(&fixture, &tmux, "work", "c-quiet")?;
    let working = report(&quiet_counting(&fixture, &tmux, 1)?, NOT_QUIET_EXIT_CODE)?;
    assert_eq!(working["quiet"], false);

    agent.report("Stop")?;
    let resting = report(&quiet_counting(&fixture, &tmux, 0)?, NOT_QUIET_EXIT_CODE)?;
    assert_eq!(resting["quiet"], false);
    assert!(resting["last_active_at"].is_string(), "{resting}");
    Ok(())
}
