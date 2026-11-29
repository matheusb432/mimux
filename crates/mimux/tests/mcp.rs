#![cfg(target_os = "linux")]

//! Drives `mimux mcp` over stdio: the tool surface every agent session loads, calls while
//! mimux-server is down, and round trips through an isolated server.

use std::time::Duration;

use serde_json::json;

use crate::support::{self, Fixture, McpSession, OwnedChild, TestResult, eventually, unused_port};

/// Bounds the tool schemas every agent session loads, so tool growth stays deliberate.
const TOOL_LIST_BYTES_MAX: usize = 8_800;

#[test]
fn serves_lean_tools_and_short_instructions_without_a_server() -> TestResult {
    let fixture = Fixture::new()?;
    let mut mcp = fixture.mcp(unused_port()?, "contract-test")?;

    let instructions = mcp.initialize["instructions"]
        .as_str()
        .ok_or("initialize omitted instructions")?;
    assert!(instructions.lines().count() <= 4, "{instructions}");
    let tools = mcp.request("tools/list", &json!({}))?;
    let mut names = tools["tools"]
        .as_array()
        .ok_or("tools/list omitted tools")?
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect::<Vec<_>>();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "agent_answer",
            "agent_dispatch",
            "agent_find",
            "gui",
            "monitor",
            "project",
            "session_find",
            "session_read",
            "session_run",
            "session_send",
            "status",
            "transcripts",
            "usage"
        ]
    );
    let bytes = tools.to_string().len();
    assert!(
        bytes <= TOOL_LIST_BYTES_MAX,
        "tool schemas grew to {bytes} bytes"
    );
    assert!(mcp.close()?.success());
    Ok(())
}

#[test]
fn calls_while_the_server_is_down_report_it_and_how_to_recover() -> TestResult {
    let fixture = Fixture::new()?;
    let port = unused_port()?;
    let mut mcp = fixture.mcp(port, "claude-code")?;

    let status = mcp.ok("status", &json!({}))?;
    assert!(status.starts_with("server: unreachable: "), "{status}");
    assert!(status.contains("`mimux up`"), "{status}");
    assert!(status.contains(&format!("\nport: {port}\n")), "{status}");
    assert!(
        status.contains(&format!("\nlog: {}\n", fixture.log_path().display())),
        "{status}"
    );
    assert!(status.contains("\ngui: unknown: "), "{status}");
    assert!(
        status.ends_with("\ncaller: claude-code outside tmux and herdr-core\n"),
        "{status}"
    );

    let project = mcp.call("project", &json!({}))?;
    assert!(project.is_error, "{project:?}");
    assert!(project.text.contains("`mimux up`"), "{project:?}");
    let invalid = mcp.call("session_find", &json!({"limit": 0}))?;
    assert!(
        invalid.is_error && invalid.text.contains("limit"),
        "{invalid:?}"
    );
    Ok(())
}

#[test]
fn status_projects_and_feeds_round_trip_through_a_real_server() -> TestResult {
    let fixture = Fixture::new()?;
    let server = fixture.start_server()?;
    let directory = fixture.add_project(server.port, "MUX", "Mimux")?;
    let mut mcp = fixture.mcp(server.port, "codex-mcp-client")?;

    let status = mcp.ok("status", &json!({}))?;
    assert!(
        status.starts_with(&format!(
            "server: reachable\nversion: {}\nport: {}\nmultiplexer: shell\n",
            env!("CARGO_PKG_VERSION"),
            server.port
        )),
        "{status}"
    );
    let log = fixture.log_path();
    assert!(
        status.contains(&format!("\nlog: {}\n", log.display())),
        "{status}"
    );
    assert!(log.exists(), "the server did not write {}", log.display());

    assert_eq!(
        mcp.ok("project", &json!({}))?,
        format!("MUX Mimux: {}\n", directory.display())
    );
    let shown = mcp.ok("project", &json!({"id": "MUX"}))?;
    assert!(
        shown.starts_with(&format!(
            "MUX Mimux\ndirectory: {}\nsession: mimux\n",
            directory.display()
        )),
        "{shown}"
    );
    let missing = mcp.call("project", &json!({"id": "ZZZ"}))?;
    assert!(missing.is_error, "{missing:?}");
    assert!(missing.text.contains("check the name"), "{missing:?}");

    assert_eq!(mcp.ok("agent_find", &json!({}))?, "no live agents\n");
    assert_eq!(
        mcp.ok("agent_find", &json!({"closed": true}))?,
        "no closed threads\n"
    );
    assert_eq!(mcp.ok("usage", &json!({}))?, "no accounts report usage\n");
    assert_eq!(mcp.ok("transcripts", &json!({}))?, "no sessions match\n");
    let unknown = mcp.call("transcripts", &json!({"id": "ffffffff"}))?;
    assert!(
        unknown.is_error
            && unknown
                .text
                .ends_with("list sessions with transcripts without id to find its ID"),
        "{unknown:?}"
    );
    let sessions = mcp.ok("session_find", &json!({"project": "MUX"}))?;
    assert!(!sessions.contains("caller"), "{sessions}");
    let refused = mcp.call(
        "agent_answer",
        &json!({"conversation": "c-1", "revision": 1, "answer": "allow"}),
    )?;
    assert!(
        refused.is_error && refused.text.contains("agent_find"),
        "{refused:?}"
    );

    drop(server);
    let status = mcp.ok("status", &json!({}))?;
    assert!(status.starts_with("server: unreachable: "), "{status}");
    assert!(!status.contains("\nmultiplexer: "), "{status}");
    Ok(())
}

/// How long a pane takes at most to show what a shell ran.
const PANE_WAIT_MAX: Duration = Duration::from_secs(10);

/// The text a session's pane shows once it holds `line`.
fn pane_showing(mcp: &mut McpSession, session: &str, line: &str) -> TestResult<String> {
    eventually(PANE_WAIT_MAX, || {
        let screen = mcp.ok("session_read", &json!({"session": session}))?;
        Ok(screen.lines().any(|shown| shown == line).then_some(screen))
    })
}

/// The value of the `key: value` header `key` in a tool result.
fn header<'a>(text: &'a str, key: &str) -> TestResult<&'a str> {
    text.lines()
        .find_map(|line| line.strip_prefix(&format!("{key}: ")))
        .ok_or_else(|| format!("no {key} header in {text}").into())
}

#[test]
fn commands_run_read_and_take_input_in_a_private_tmux() -> TestResult {
    let fixture = Fixture::new()?;
    let Some(tmux) = fixture.start_tmux_server()? else {
        return Ok(());
    };
    let port = tmux.server.port;
    let directory = fixture.add_project(port, "MUX", "Mimux")?;
    fixture.activate_profile_with(port, "MUX")?;
    let mut mcp = fixture.mcp(port, "claude-code")?;

    let ran = mcp.ok(
        "session_run",
        &json!({"project": "MUX", "command": "echo ran-$((6 * 7))"}),
    )?;
    assert!(
        ran.starts_with("session: mimux\npane: %")
            && ran.ends_with("\ncreated: true\ntab: saved\n"),
        "{ran}"
    );
    let pane = header(&ran, "pane")?.to_owned();
    let screen = pane_showing(&mut mcp, "mimux", "ran-42")?;
    assert!(
        screen.starts_with(&format!("session: mimux\npane: {pane}\n\n")),
        "{screen}"
    );

    let typed = mcp.ok(
        "session_send",
        &json!({"session": "mimux", "pane": pane, "text": "echo typed-$((2 + 3))", "keys": ["Enter"]}),
    )?;
    assert_eq!(
        typed,
        format!("typed into mimux {pane}; session_read shows the result\n")
    );
    pane_showing(&mut mcp, "mimux", "typed-5")?;
    let tail = mcp.ok("session_read", &json!({"session": "mimux", "lines": 2}))?;
    assert!(tail.ends_with("\n\ntyped-5\n$\n"), "{tail}");

    let sessions = mcp.ok("session_find", &json!({"project": "MUX"}))?;
    assert!(
        sessions.contains(&format!(
            "\nmimux project=MUX live tab command=sh directory={}\n",
            directory.display()
        )),
        "{sessions}"
    );
    let mut inside = fixture.mcp_in_pane(&tmux, &pane, "codex-mcp-client")?;
    let sessions = inside.ok("session_find", &json!({"project": "MUX"}))?;
    assert!(sessions.contains(" directory="), "{sessions}");
    assert!(sessions.contains(" caller\n"), "{sessions}");
    let status = inside.ok("status", &json!({}))?;
    assert!(
        status.ends_with(&format!(
            "\ncaller: codex-mcp-client in session mimux, pane {pane}\n"
        )),
        "{status}"
    );

    let again = mcp.ok(
        "session_run",
        &json!({"session": "mimux", "command": "sleep 30"}),
    )?;
    assert!(again.contains("\ncreated: false\n"), "{again}");
    let busy = eventually(PANE_WAIT_MAX, || {
        let outcome = mcp.call(
            "session_run",
            &json!({"session": "mimux", "command": "echo too-soon"}),
        )?;
        Ok(outcome.is_error.then_some(outcome.text))
    })?;
    assert!(busy.contains("rather than a shell"), "{busy}");
    let missing = mcp.call("session_read", &json!({"session": "absent"}))?;
    assert!(missing.is_error, "{missing:?}");
    Ok(())
}

#[test]
fn dispatches_wait_for_the_agent_to_report_or_show_why_it_did_not() -> TestResult {
    let fixture = Fixture::new()?;
    let Some(tmux) = fixture.start_tmux_server()? else {
        return Ok(());
    };
    let port = tmux.server.port;
    fixture.add_project(port, "MUX", "Mimux")?;
    fixture.activate_profile_with(port, "MUX")?;
    // claude records its arguments as the shell split them, then reports the session start its
    // hook would and stays in the pane as the agent does.
    let arguments = fixture.path("claude-arguments");
    fixture.install(
        "claude",
        &format!(
            "printf '%s\\n' \"$@\" > '{}'\n\
             printf '{{\"session_id\":\"c-dispatched\",\"hook_event_name\":\"SessionStart\",\
             \"source\":\"startup\",\"cwd\":\"%s\"}}' \"$PWD\" | '{}' --port {port} agents report\n\
             exec sleep 60\n",
            arguments.display(),
            support::mimux_executable().display(),
        ),
    )?;
    fixture.install(
        "codex",
        "echo 'codex: sign in with codex login first'\nexec sleep 60\n",
    )?;
    let mut mcp = fixture.mcp(port, "claude-code")?;

    let dispatched = mcp.ok(
        "agent_dispatch",
        &json!({
            "project": "MUX",
            "prompt": "Start with the tests; don't push $HOME",
            "wait": 20,
        }),
    )?;
    let pane = header(&dispatched, "pane")?;
    assert_eq!(
        dispatched,
        format!(
            "session: mimux\npane: {pane}\ncreated: true\ntab: saved\n\
             c-dispatched claude idle session=mimux pane={pane} revision=0\n"
        )
    );
    assert_eq!(
        std::fs::read_to_string(&arguments)?,
        "Start with the tests; don't push $HOME\n"
    );

    let silent = mcp.ok("agent_dispatch", &json!({"agent": "codex", "wait": 3}))?;
    assert!(
        silent.starts_with("session: codex\npane: %") && silent.contains("\ncreated: true\n"),
        "{silent}"
    );
    assert!(
        silent.contains("\nagent: none reported within 3s; agent_find lists it once it does\n\n"),
        "{silent}"
    );
    assert!(
        silent.ends_with("\ncodex: sign in with codex login first\n"),
        "{silent}"
    );
    Ok(())
}

/// How long a recording takes at most to hold its first sample.
const SAMPLE_WAIT_MAX: Duration = Duration::from_secs(15);

#[test]
fn monitors_snapshot_record_report_stop_and_read_clients_through_a_real_server() -> TestResult {
    let fixture = Fixture::new()?;
    // The stand-in tmux names this test's process as the tmux server and a sleep as session
    // work's only pane, as the server's own tests do.
    let pane = OwnedChild(std::process::Command::new("sleep").arg("600").spawn()?);
    let tmux_server = std::process::id();
    let server = fixture.start_stub_tmux_server(&format!(
        "pane\t{tmux_server}\t{}\twork\nclient\t1\t0\twork\n",
        pane.0.id()
    ))?;
    let port = server.port;
    let mut mcp = fixture.mcp(port, "claude-code")?;

    let snapshot = mcp.ok("monitor", &json!({"action": "snapshot", "top": 1}))?;
    assert!(snapshot.starts_with("snapshot: "), "{snapshot}");
    assert!(
        snapshot.contains(&format!("tmux server: pid {tmux_server}")),
        "{snapshot}"
    );
    assert!(snapshot.contains("\n- work: "), "{snapshot}");

    let started = mcp.ok(
        "monitor",
        &json!({"action": "start", "minutes": 1, "interval_seconds": 5, "label": "check"}),
    )?;
    let id = started
        .split_whitespace()
        .next()
        .ok_or("the start named no monitor")?
        .to_owned();
    assert!(
        started.starts_with(&format!("{id} running \"check\" started ")),
        "{started}"
    );
    assert!(
        started.ends_with(&format!(
            "\nwait with `mimux --port {port} monitor wait {id}` as a background process, \
             then call monitor with action=report and id={id}\n"
        )),
        "{started}"
    );
    let listed = mcp.ok("monitor", &json!({"action": "list"}))?;
    assert!(
        listed.starts_with(&format!("{id} running \"check\" ")) && listed.lines().count() == 1,
        "{listed}"
    );

    let report = eventually(SAMPLE_WAIT_MAX, || {
        let report = mcp.ok("monitor", &json!({"action": "report", "id": id}))?;
        Ok(report.contains("\n- work: ").then_some(report))
    })?;
    assert!(
        report.starts_with(&format!("monitor: {id} running \"check\" started ")),
        "{report}"
    );
    assert!(
        report.contains(&format!("\ntmux server: pid {tmux_server}, ")),
        "{report}"
    );

    let stopped = mcp.ok("monitor", &json!({"action": "stop", "id": id}))?;
    assert!(
        stopped.starts_with(&format!("{id} stopped \"check\" started ")),
        "{stopped}"
    );
    let again = mcp.call("monitor", &json!({"action": "stop", "id": id}))?;
    assert!(
        again.is_error
            && again
                .text
                .ends_with("; action=list shows each kept monitor and its state"),
        "{again:?}"
    );
    let unknown = mcp.call("monitor", &json!({"action": "report", "id": "00000000"}))?;
    assert!(
        unknown.is_error && unknown.text.contains("action=list"),
        "{unknown:?}"
    );
    let stray = mcp.call("monitor", &json!({"action": "list", "top": 3}))?;
    assert!(
        stray.is_error && stray.text == "top applies only to report and snapshot",
        "{stray:?}"
    );
    let clients = mcp.ok("monitor", &json!({"action": "clients"}))?;
    assert!(
        clients.starts_with("since: ")
            && clients.ends_with("\nno paired browser reported events since then\n"),
        "{clients}"
    );
    Ok(())
}
