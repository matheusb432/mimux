#![cfg(test)]

//! Drives the release `pwf-mcp` child over stdio against an isolated pwf-server.

#[path = "stdio/support.rs"]
mod support;

use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use anyhow::{Context as _, ensure};
use serde_json::json;
use support::Fixture;

/// Bounds the tool schemas every agent session loads, so tool growth stays deliberate.
const TOOL_LIST_BYTES_MAX: usize = 6_900;

fn created_path(text: &str) -> anyhow::Result<&str> {
    text.split_once("created: ")
        .map(|(_, path)| path.trim())
        .with_context(|| format!("unexpected creation output: {text}"))
}

#[test]
fn serves_lean_tools_and_short_instructions() -> anyhow::Result<()> {
    let fixture = Fixture::with_server()?;
    let mut mcp = fixture.mcp(&fixture.path(""))?;
    let instructions = mcp.initialize["instructions"]
        .as_str()
        .context("initialize omitted instructions")?;
    assert!(instructions.lines().count() <= 4, "{instructions}");
    let tools = mcp.request("tools/list", &json!({}))?;
    let listed = tools["tools"]
        .as_array()
        .context("tools/list omitted tools")?;
    for tool in listed {
        assert_eq!(
            tool["_meta"]["anthropic/alwaysLoad"],
            json!(true),
            "Claude Code would defer {tool}"
        );
    }
    let mut names: Vec<_> = listed
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "note_add",
            "project",
            "task_add",
            "task_claim",
            "task_find",
            "task_get",
            "task_land",
            "task_update"
        ]
    );
    let bytes = tools.to_string().len();
    assert!(
        bytes <= TOOL_LIST_BYTES_MAX,
        "tool schemas grew to {bytes} bytes"
    );
    Ok(())
}

#[test]
fn task_lifecycle_round_trips_through_tools() -> anyhow::Result<()> {
    let fixture = Fixture::with_server()?;
    let project = fixture.add_project("ALP", "Alpha")?;
    let mut mcp = fixture.mcp(&project.source)?;

    let created = mcp.ok(
        "task_add",
        &json!({
            "title": "Ship the session launcher",
            "body": "## Goals\n\n- launch sessions\n",
            "priority": "high",
            "tags": ["agents"],
        }),
    )?;
    assert!(created.starts_with("ALP-0001 created: "), "{created}");
    let path = created_path(&created)?;
    assert!(fs::read_to_string(path)?.contains("- launch sessions"));

    let task = mcp.ok("task_get", &json!({"id": "alp1"}))?;
    assert!(
        task.starts_with(
            "ALP-0001 [active] Ship the session launcher\npriority: high\ntags: agents\n"
        ),
        "{task}"
    );
    assert!(task.contains(&format!("file: {path}\n")), "{task}");
    assert!(task.ends_with("## Goals\n\n- launch sessions\n"), "{task}");
    let header = mcp.ok("task_get", &json!({"id": "ALP-0001", "body": false}))?;
    assert!(!header.contains("## Goals"), "{header}");

    let updated = mcp.ok(
        "task_update",
        &json!({"id": "ALP-0001", "title": "Launch sessions", "priority": "none", "tags": []}),
    )?;
    assert_eq!(updated, "ALP-0001 [active] Launch sessions\n");
    let task = mcp.ok("task_get", &json!({"id": "ALP-0001", "body": false}))?;
    assert!(
        !task.contains("priority:") && !task.contains("tags:"),
        "{task}"
    );

    let listed = mcp.ok("task_find", &json!({}))?;
    assert_eq!(
        listed,
        "scope: ALP (working directory)\nALP-0001 [active, medium] Launch sessions\n"
    );
    let searched = mcp.ok("task_find", &json!({"query": "sesions", "project": "ALP"}))?;
    assert_eq!(searched, "ALP-0001 [active, medium] Launch sessions\n");

    let closed = mcp.ok(
        "task_update",
        &json!({"id": "ALP-0001", "status": "done", "report": "Shipped.", "commits": "abc123..def456"}),
    )?;
    assert_eq!(closed, "ALP-0001 [done] Launch sessions\n");
    let task = mcp.ok("task_get", &json!({"id": "ALP-0001", "body": false}))?;
    assert!(task.contains("commits: abc123..def456\n"), "{task}");
    assert!(task.contains("completed: "), "{task}");
    assert_eq!(
        mcp.ok("task_find", &json!({}))?,
        "scope: ALP (working directory)\nno matching tasks\n"
    );

    let amended = mcp.ok(
        "task_update",
        &json!({"id": "ALP-0001", "report": "Shipped behind a flag.", "priority": "low"}),
    )?;
    assert_eq!(amended, "ALP-0001 [done] Launch sessions\n");
    let task = mcp.ok("task_get", &json!({"id": "ALP-0001"}))?;
    assert!(
        task.ends_with("### Report\n\nShipped behind a flag.\n"),
        "{task}"
    );
    assert!(task.contains("commits: abc123..def456\n"), "{task}");
    let outcome = mcp.call("task_update", &json!({"id": "ALP-0001", "status": "done"}))?;
    assert!(
        outcome.is_error && outcome.text.contains("already done"),
        "{outcome:?}"
    );

    let reopened = mcp.ok(
        "task_update",
        &json!({"id": "ALP-0001", "status": "active"}),
    )?;
    assert_eq!(reopened, "ALP-0001 [active] Launch sessions\n");
    Ok(())
}

#[test]
fn blockers_report_their_current_statuses() -> anyhow::Result<()> {
    let fixture = Fixture::with_server()?;
    fixture.add_project("ALP", "Alpha")?;
    let mut mcp = fixture.mcp(&fixture.path(""))?;
    mcp.ok("task_add", &json!({"project": "ALP", "title": "Design"}))?;
    mcp.ok(
        "task_add",
        &json!({"project": "ALP", "title": "Build", "blocked_by": ["alp1"]}),
    )?;
    let task = mcp.ok("task_get", &json!({"id": "ALP-0002"}))?;
    assert!(task.contains("blocked_by: ALP-0001 active\n"), "{task}");
    mcp.ok("task_update", &json!({"id": "ALP-0001", "status": "done"}))?;
    let task = mcp.ok("task_get", &json!({"id": "ALP-0002"}))?;
    assert!(task.contains("blocked_by: ALP-0001 done\n"), "{task}");
    Ok(())
}

#[test]
fn groups_and_blockers_fold_task_lists() -> anyhow::Result<()> {
    let fixture = Fixture::with_server()?;
    let project = fixture.add_project("ALP", "Alpha")?;
    let mut mcp = fixture.mcp(&project.source)?;
    mcp.ok("task_add", &json!({"title": "Design"}))?;
    mcp.ok(
        "task_add",
        &json!({"title": "Build", "blocked_by": ["alp1"]}),
    )?;
    let created = mcp.ok(
        "task_add",
        &json!({"title": "Write docs", "group": "release_prep/docs"}),
    )?;
    assert!(
        created.ends_with("\ncreated group release_prep\ncreated group release_prep/docs\n"),
        "{created}"
    );
    mcp.ok(
        "task_add",
        &json!({"title": "Tag release", "group": "release_prep", "blocked_by": ["alp1"], "followup": false}),
    )?;

    let listed = mcp.ok("task_find", &json!({}))?;
    assert!(
        listed.contains("ALP-0001 [active, medium] Design (+1 blocked)\n"),
        "{listed}"
    );
    assert!(
        listed.contains("▸ release_prep (2) next ALP-0003 [active, medium] Write docs\n"),
        "{listed}"
    );
    assert!(!listed.contains("ALP-0002"), "{listed}");
    let flat = mcp.ok("task_find", &json!({"flat": true}))?;
    assert!(
        flat.contains("ALP-0002 [active, medium] Build (blocked)\n"),
        "{flat}"
    );
    assert!(
        flat.contains("ALP-0004 [active, medium] Tag release (blocked) (group: release_prep)\n"),
        "{flat}"
    );
    let group = mcp.ok("task_find", &json!({"group": "docs"}))?;
    assert!(
        group.ends_with("\nALP-0003 [active, medium] Write docs\n"),
        "{group}"
    );
    let searched = mcp.ok("task_find", &json!({"query": "release"}))?;
    assert!(
        searched.contains("ALP-0004 [active, medium] Tag release (group: release_prep)\n"),
        "{searched}"
    );

    let task = mcp.ok("task_get", &json!({"id": "alp4", "body": false}))?;
    assert!(
        task.contains("group: release_prep\nfold: independent\n"),
        "{task}"
    );
    let updated = mcp.ok(
        "task_update",
        &json!({"id": "alp4", "group": "", "followup": true}),
    )?;
    assert_eq!(updated, "ALP-0004 [active] Tag release\n");
    let task = mcp.ok("task_get", &json!({"id": "alp4", "body": false}))?;
    assert!(
        !task.contains("group:") && task.contains("fold: followup\n"),
        "{task}"
    );
    let shown = mcp.ok("project", &json!({"id": "ALP"}))?;
    assert!(
        shown.ends_with("group release_prep (0 open)\ngroup release_prep/docs (1 open)\n"),
        "{shown}"
    );
    Ok(())
}

#[test]
fn group_searches_select_descendants_before_the_result_limit() -> anyhow::Result<()> {
    let fixture = Fixture::with_server()?;
    let project = fixture.add_project("ALP", "Alpha")?;
    let mut mcp = fixture.mcp(&project.source)?;
    mcp.ok(
        "task_add",
        &json!({
            "title": "Parent", "body": "needle", "group": "release_prep"
        }),
    )?;
    mcp.ok(
        "task_add",
        &json!({
            "title": "Child", "body": "needle", "group": "release_prep/docs"
        }),
    )?;
    mcp.ok(
        "task_add",
        &json!({
            "title": "Needle sibling", "group": "other"
        }),
    )?;
    let found = mcp.ok(
        "task_find",
        &json!({
            "query": "needle", "group": "release_prep", "limit": 1
        }),
    )?;
    assert_eq!(
        found,
        "scope: ALP (working directory)\n\
         ALP-0002 [active, medium] Child (group: release_prep/docs)\n1 more not shown\n"
    );
    for group in ["docs", "release_prep/docs"] {
        let found = mcp.ok(
            "task_find",
            &json!({
                "query": "needle", "group": group, "limit": 1
            }),
        )?;
        assert_eq!(
            found,
            "scope: ALP (working directory)\n\
             ALP-0002 [active, medium] Child (group: release_prep/docs)\n"
        );
    }
    Ok(())
}

#[test]
fn projects_list_and_show_note_paths() -> anyhow::Result<()> {
    let fixture = Fixture::with_server()?;
    fixture.add_project("ALP", "Alpha")?;
    fixture.add_project("BET", "Beta")?;
    let mut mcp = fixture.mcp(&fixture.path(""))?;
    assert_eq!(mcp.ok("project", &json!({}))?, "ALP Alpha\nBET Beta\n");

    let created = mcp.ok(
        "note_add",
        &json!({"project": "ALP", "title": "Caching", "content": "Prefer read-through caches."}),
    )?;
    let path = created_path(&created)?;
    assert!(fs::read_to_string(path)?.contains("read-through"));
    let project = mcp.ok("project", &json!({"id": "alp"}))?;
    assert!(
        project.contains(&format!("note ALP-NOTE-0001 Caching: {path}\n")),
        "{project}"
    );
    Ok(())
}

#[test]
fn task_land_refuses_until_landing_is_on_then_lands_the_worktree_the_caller_names()
-> anyhow::Result<()> {
    let fixture = Fixture::with_server()?;
    let project = fixture.add_project("ALP", "Alpha")?;
    let git = |directory: &std::path::Path, arguments: &[&str]| -> anyhow::Result<String> {
        let output = std::process::Command::new("git")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", fixture.path("gitconfig"))
            .args([
                "-c",
                "user.name=Land Test",
                "-c",
                "user.email=land@example.com",
            ])
            .arg("-C")
            .arg(directory)
            .args(arguments)
            .output()?;
        ensure!(
            output.status.success(),
            "git {arguments:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(String::from_utf8(output.stdout)?.trim().to_string())
    };
    git(
        &project.source,
        &["init", "--quiet", "--initial-branch=main"],
    )?;
    fs::write(project.source.join("README.md"), "alpha\n")?;
    git(&project.source, &["add", "README.md"])?;
    git(&project.source, &["commit", "--quiet", "-m", "start"])?;
    fixture.pwf(&["task", "add", "Alpha", "Ship it / ship it"])?;
    let worktree = fixture.path("src/Alpha.alp1");
    let worktree_argument = worktree.to_string_lossy().into_owned();
    git(
        &project.source,
        &[
            "worktree",
            "add",
            "--quiet",
            "-b",
            "feature",
            &worktree_argument,
            "HEAD",
        ],
    )?;
    fs::write(worktree.join("one.txt"), "one")?;
    git(&worktree, &["add", "one.txt"])?;
    git(&worktree, &["commit", "--quiet", "-m", "add one"])?;
    let head = git(&worktree, &["rev-parse", "HEAD"])?;
    let mut mcp = fixture.mcp_as("codex-mcp-client", &fixture.path(""), &[])?;
    let meta = json!({
        "threadId": "thread-land",
        "x-codex-turn-metadata": {"workspaces": {(worktree_argument): {}}}
    });
    let land = json!({"ids": ["alp1"], "report": "Shipped."});

    let refused = mcp.call_with_meta("task_land", &land, &meta)?;
    assert!(
        refused.is_error && refused.text.contains("landing is off for project ALP"),
        "{refused:?}"
    );

    fixture.pwf(&["project", "edit", "ALP", "--land", "builtin"])?;
    assert_eq!(
        mcp.call_with_meta("task_land", &land, &meta)?.text,
        format!(
            "landed feature on main at {} (1 commit); ALP-0001 closed; worktree removed, continue \
             in {}\n",
            &head[..12],
            project.source.display()
        )
    );
    assert_eq!(git(&project.source, &["rev-parse", "main"])?, head);
    assert_eq!(fs::read_dir(&worktree)?.count(), 0);
    let task = mcp.ok("task_get", &json!({"id": "ALP-0001", "body": false}))?;
    assert!(task.starts_with("ALP-0001 [done]"), "{task}");
    Ok(())
}

#[test]
fn invalid_requests_return_tool_errors() -> anyhow::Result<()> {
    let fixture = Fixture::with_server()?;
    fixture.add_project("ALP", "Alpha")?;
    let mut mcp = fixture.mcp(&fixture.path(""))?;

    let outcome = mcp.call("task_get", &json!({"id": "not a task"}))?;
    assert!(
        outcome.is_error && outcome.text.contains("invalid task ID"),
        "{outcome:?}"
    );

    let outcome = mcp.call("task_add", &json!({"title": "Orphan"}))?;
    assert!(
        outcome.is_error && outcome.text.contains("project is required"),
        "{outcome:?}"
    );

    let outcome = mcp.call("task_get", &json!({"id": "ALP-0009"}))?;
    assert!(outcome.is_error, "{outcome:?}");

    mcp.ok("task_add", &json!({"project": "ALP", "title": "Design"}))?;
    let outcome = mcp.call("task_update", &json!({"id": "ALP-0001", "report": "Done."}))?;
    assert!(
        outcome.is_error && outcome.text.contains("is open"),
        "{outcome:?}"
    );
    let outcome = mcp.call(
        "task_update",
        &json!({"id": "ALP-0001", "status": "active", "report": "Done."}),
    )?;
    assert!(
        outcome.is_error && outcome.text.contains("require status"),
        "{outcome:?}"
    );
    Ok(())
}

#[test]
fn projects_resolve_by_name_and_tags_and_groups_take_hyphens() -> anyhow::Result<()> {
    let fixture = Fixture::with_server()?;
    fixture.add_project("NOVA", "nova-go")?;
    fixture.add_project("POD", "podcast")?;
    let mut mcp = fixture.mcp(&fixture.path(""))?;

    let created = mcp.ok(
        "task_add",
        &json!({
            "project": "NoVA-go",
            "title": "Shell extension",
            "tags": ["gnome-shell", "Check-Live"],
            "group": "Release-Prep/docs",
        }),
    )?;
    assert!(created.starts_with("NOVA-0001 created: "), "{created}");
    let task = mcp.ok("task_get", &json!({"id": "nova1", "body": false}))?;
    assert!(task.contains("tags: gnome_shell, check_live\n"), "{task}");
    assert!(task.contains("group: release_prep/docs\n"), "{task}");
    assert!(
        mcp.ok("project", &json!({"id": "podcast"}))?
            .starts_with("POD podcast\n")
    );
    let found = mcp.ok("task_find", &json!({"project": "nova-go", "flat": true}))?;
    assert!(found.contains("NOVA-0001"), "{found}");
    mcp.ok(
        "note_add",
        &json!({"project": "podcast", "title": "Picks", "tags": ["audio-picks"]}),
    )?;

    let outcome = mcp.call("task_find", &json!({"project": "nova-o"}))?;
    assert!(outcome.is_error, "{outcome:?}");
    assert_eq!(
        outcome.text,
        "project not found: \"nova-o\"; use an ID or name from: NOVA (nova-go), POD (podcast)"
    );
    let outcome = mcp.call(
        "task_add",
        &json!({"project": "NOVA", "title": "Bad", "group": "agent ergonomics"}),
    )?;
    assert!(
        outcome.is_error
            && outcome.text.contains("\"agent ergonomics\"")
            && outcome.text.contains("without spaces or dots"),
        "{outcome:?}"
    );
    let outcome = mcp.call(
        "task_add",
        &json!({"project": "NOVA", "title": "Bad", "tags": ["ghostty-1.4"]}),
    )?;
    assert!(
        outcome.is_error && outcome.text.contains("invalid tag \"ghostty-1.4\""),
        "{outcome:?}"
    );
    Ok(())
}

#[test]
fn closing_a_task_that_is_not_active_names_its_state_and_writes_nothing() -> anyhow::Result<()> {
    let fixture = Fixture::with_server()?;
    let project = fixture.add_project("ALP", "Alpha")?;
    let mut mcp = fixture.mcp(&project.source)?;
    mcp.ok("task_add", &json!({"title": "Deferred"}))?;
    mcp.ok("task_add", &json!({"title": "Finished"}))?;
    mcp.ok(
        "task_update",
        &json!({"id": "ALP-0001", "status": "backlog"}),
    )?;
    mcp.ok(
        "task_update",
        &json!({"id": "ALP-0002", "status": "done", "report": "Shipped."}),
    )?;

    let outcome = mcp.call(
        "task_update",
        &json!({"id": "ALP-0001", "status": "done", "tags": ["late"]}),
    )?;
    assert_eq!(
        outcome.text,
        "ALP-0001 is in the backlog; call task_update with status=active first, then close it"
    );
    let outcome = mcp.call(
        "task_update",
        &json!({"id": "ALP-0001", "status": "cancelled", "report": "Dropped."}),
    )?;
    assert!(
        outcome.is_error && outcome.text.contains("ALP-0001 is in the backlog"),
        "{outcome:?}"
    );
    let outcome = mcp.call(
        "task_update",
        &json!({"id": "ALP-0002", "status": "done", "report": "Again.", "tags": ["late"]}),
    )?;
    assert_eq!(
        outcome.text,
        "ALP-0002 is already done; to change its report, commits, or other metadata, call task_update without status"
    );
    for id in ["ALP-0001", "ALP-0002"] {
        let task = mcp.ok("task_get", &json!({"id": id, "body": false}))?;
        assert!(!task.contains("tags:"), "{task}");
    }
    Ok(())
}

#[test]
fn a_paused_projects_tasks_read_while_writes_name_its_status_and_write_nothing()
-> anyhow::Result<()> {
    let fixture = Fixture::with_server()?;
    let project = fixture.add_project("ALP", "Alpha")?;
    let mut mcp = fixture.mcp(&project.source)?;
    mcp.ok("task_add", &json!({"title": "Archived"}))?;
    fixture.pwf(&["project", "pause", "ALP"])?;
    let tasks = fixture.path("tasks").join("Alpha");
    let before = directory_snapshot(&tasks)?;

    let task = mcp.ok("task_get", &json!({"id": "ALP-0001", "body": false}))?;
    assert!(task.starts_with("ALP-0001 [active] Archived\n"), "{task}");
    for (tool, arguments) in [
        (
            "task_update",
            json!({"id": "ALP-0001", "status": "backlog"}),
        ),
        (
            "task_update",
            json!({"id": "ALP-0001", "status": "done", "report": "Shipped."}),
        ),
        ("task_add", json!({"project": "ALP", "title": "Another"})),
        ("note_add", json!({"project": "ALP", "title": "Picks"})),
    ] {
        let outcome = mcp.call(tool, &arguments)?;
        assert!(
            outcome.is_error
                && outcome.text.contains("project ALP is paused")
                && outcome.text.contains("`pwf project resume ALP`"),
            "{tool} {arguments}: {outcome:?}"
        );
    }
    assert_eq!(directory_snapshot(&tasks)?, before);
    Ok(())
}

/// Every file below `directory` with its contents, in path order.
fn directory_snapshot(directory: &Path) -> anyhow::Result<Vec<(PathBuf, Vec<u8>)>> {
    let mut files = Vec::new();
    let mut pending = vec![directory.to_path_buf()];
    while let Some(next) = pending.pop() {
        for entry in fs::read_dir(&next)? {
            let path = entry?.path();
            if path.is_dir() {
                pending.push(path);
            } else {
                files.push((path.clone(), fs::read(&path)?));
            }
        }
    }
    files.sort();
    Ok(files)
}

/// Polls until a tool result satisfies `done`, because claims settle asynchronously.
fn wait_for(
    mcp: &mut support::McpSession,
    tool: &str,
    arguments: &serde_json::Value,
    done: impl Fn(&str) -> bool,
) -> anyhow::Result<String> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let outcome = mcp.call(tool, arguments)?;
        // A call that races the child noticing a lost server connection fails once before the
        // child reconnects.
        let unanswered = outcome.is_error && outcome.text.starts_with("pwf-server did not answer");
        ensure!(
            !outcome.is_error || unanswered,
            "{tool} failed: {}",
            outcome.text
        );
        if !unanswered && done(&outcome.text) {
            return Ok(outcome.text);
        }
        ensure!(
            Instant::now() < deadline,
            "{tool} never settled: {}",
            outcome.text
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn claims_are_exclusive_visible_and_released_when_the_agent_exits() -> anyhow::Result<()> {
    let fixture = Fixture::with_server()?;
    let project = fixture.add_project("ALP", "Alpha")?;
    let mut first = fixture.mcp(&project.source)?;
    first.ok("task_add", &json!({"title": "Shared work"}))?;

    assert_eq!(
        first.ok("task_claim", &json!({"id": "alp1"}))?,
        "ALP-0001 claimed by contract-test\n"
    );
    assert_eq!(
        first.ok("task_claim", &json!({"id": "alp1"}))?,
        "ALP-0001 is already claimed by this agent\n"
    );
    let task = first.ok("task_get", &json!({"id": "ALP-0001", "body": false}))?;
    assert!(task.contains("claimed_by: contract-test since "), "{task}");
    assert!(task.contains("(this agent)"), "{task}");

    let mut second = fixture.mcp(&project.source)?;
    let refused = second.ok("task_claim", &json!({"id": "ALP-0001"}))?;
    assert!(
        refused.starts_with("ALP-0001 is claimed by contract-test since ")
            && refused.ends_with("; pass takeover to replace it\n"),
        "{refused}"
    );
    let running = second.ok("task_find", &json!({"running": true}))?;
    assert!(
        running.ends_with("ALP-0001 [active, medium] Shared work (running: contract-test)\n"),
        "{running}"
    );
    let listed = fixture.pwf(&["task", "list", "--running"])?;
    assert!(
        listed.contains("Shared work (running: contract-test)"),
        "{listed}"
    );

    first.close()?;
    wait_for(
        &mut second,
        "task_find",
        &json!({"running": true}),
        |text| text.ends_with("no matching tasks\n"),
    )?;
    assert_eq!(
        second.ok("task_claim", &json!({"id": "ALP-0001"}))?,
        "ALP-0001 claimed by contract-test\n"
    );
    assert_eq!(
        second.ok("task_claim", &json!({"id": "ALP-0001", "release": true}))?,
        "ALP-0001 released\n"
    );
    Ok(())
}

#[test]
fn claude_claims_name_their_conversation_in_running_task_json() -> anyhow::Result<()> {
    let fixture = Fixture::with_server()?;
    let project = fixture.add_project("ALP", "Alpha")?;
    let mut claude = fixture.mcp_as(
        "claude-code",
        &project.source,
        &[("CLAUDE_CODE_SESSION_ID", "conversation-1".as_ref())],
    )?;
    claude.ok("task_add", &json!({"title": "Claimed mid-session"}))?;
    claude.ok("task_claim", &json!({"id": "ALP-0001"}))?;

    let listed: serde_json::Value =
        serde_json::from_str(&fixture.pwf(&["task", "list", "--running", "--long=json"])?)?;
    assert_eq!(listed[0]["id"], "ALP-0001");
    assert_eq!(listed[0]["claim"]["agent"], "claude");
    assert_eq!(listed[0]["claim"]["session_id"], serde_json::Value::Null);
    assert_eq!(listed[0]["claim"]["conversation_id"], "conversation-1");
    Ok(())
}

#[test]
#[cfg(unix)]
fn running_tasks_recover_after_repeated_graceful_server_restarts() -> anyhow::Result<()> {
    let mut fixture = Fixture::with_server()?;
    let project = fixture.add_project("ALP", "Alpha")?;
    let mut owner = fixture.mcp(&project.source)?;
    owner.ok("task_add", &json!({"title": "Running work"}))?;
    owner.ok("task_add", &json!({"title": "Unclaimed work"}))?;
    owner.ok("task_claim", &json!({"id": "ALP-0001"}))?;

    for _ in 0..2 {
        fixture.stop_server()?;
        fixture.start_server()?;
        wait_for(
            &mut owner,
            "task_get",
            &json!({"id": "ALP-0001", "body": false}),
            |text| text.contains("(this agent)"),
        )?;
        let running = fixture.pwf(&["ls", "--running"])?;
        assert!(running.contains("ALP-0001"), "{running}");
        assert!(!running.contains("ALP-0002"), "{running}");
    }

    owner.close()?;
    let mut observer = fixture.mcp(&project.source)?;
    wait_for(
        &mut observer,
        "task_find",
        &json!({"running": true}),
        |text| text.ends_with("no matching tasks\n"),
    )?;
    Ok(())
}

#[test]
fn running_tasks_recover_after_a_crash_and_abandoned_claims_stay_released() -> anyhow::Result<()> {
    let mut fixture = Fixture::with_server()?;
    let project = fixture.add_project("ALP", "Alpha")?;
    let mut owner = fixture.mcp(&project.source)?;
    let mut exiting = fixture.mcp(&project.source)?;
    for title in ["Running work", "Released work", "Abandoned work"] {
        owner.ok("task_add", &json!({"title": title}))?;
    }
    owner.ok("task_claim", &json!({"id": "ALP-0001"}))?;
    owner.ok("task_claim", &json!({"id": "ALP-0002"}))?;
    exiting.ok("task_claim", &json!({"id": "ALP-0003"}))?;

    fixture.crash_server()?;
    assert_eq!(
        owner.ok("task_claim", &json!({"id": "ALP-0002", "release": true}))?,
        "ALP-0002 released\n"
    );
    exiting.close()?;
    fixture.start_server()?;
    wait_for(
        &mut owner,
        "task_get",
        &json!({"id": "ALP-0001", "body": false}),
        |text| text.contains("(this agent)"),
    )?;
    let running = fixture.pwf(&["ls", "--running"])?;
    assert!(running.contains("ALP-0001"), "{running}");
    assert!(!running.contains("ALP-0002"), "{running}");
    assert!(!running.contains("ALP-0003"), "{running}");
    Ok(())
}

#[test]
#[cfg(unix)]
fn recovery_respects_new_owners_and_tasks_closed_during_downtime() -> anyhow::Result<()> {
    let mut fixture = Fixture::with_server()?;
    let project = fixture.add_project("ALP", "Alpha")?;
    let mut owner = fixture.mcp(&project.source)?;
    for title in ["Shared work", "Finished work"] {
        owner.ok("task_add", &json!({"title": title}))?;
    }
    for id in ["ALP-0001", "ALP-0002"] {
        owner.ok("task_claim", &json!({"id": id, "takeover": true}))?;
    }

    owner.suspend()?;
    fixture.crash_server()?;
    fixture.start_server()?;
    let mut successor = fixture.mcp(&project.source)?;
    successor.ok("task_claim", &json!({"id": "ALP-0001"}))?;
    successor.ok("task_update", &json!({"id": "ALP-0002", "status": "done"}))?;
    owner.resume()?;

    let task = wait_for(
        &mut owner,
        "task_get",
        &json!({"id": "ALP-0001", "body": false}),
        |text| !text.contains("(this agent)"),
    )?;
    assert!(task.contains("claimed_by:"), "{task}");
    let task = successor.ok("task_get", &json!({"id": "ALP-0001", "body": false}))?;
    assert!(task.contains("(this agent)"), "{task}");

    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let result = owner.call("task_claim", &json!({"id": "ALP-0002"}))?;
        if result.is_error {
            break;
        }
        anyhow::ensure!(
            Instant::now() < deadline,
            "completed claim was retained: {}",
            result.text
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

#[test]
fn dispatched_tasks_resume_without_launch_environment_and_keep_their_commit_baseline()
-> anyhow::Result<()> {
    let mut fixture = Fixture::with_server()?;
    let project = fixture.add_project("ALP", "Alpha")?;
    fixture.pwf(&["task", "add", "ALP", "Dispatched work"])?;

    // A hermetic `git` that reports whatever commit the test checks out.
    let bin = fixture.path("bin");
    fs::create_dir_all(&bin)?;
    let head = fixture.path("head");
    fs::write(&head, "aaaaaaaaaaaa\n")?;
    let git = bin.join("git");
    fs::write(&git, format!("#!/bin/sh\ncat '{}'\n", head.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        fs::set_permissions(&git, fs::Permissions::from_mode(0o755))?;
    }
    let path = std::env::join_paths(std::iter::once(bin).chain(std::env::split_paths(
        &std::env::var_os("PATH").unwrap_or_default(),
    )))?;
    let mut mcp = fixture.mcp_with(
        &project.source,
        &[
            ("PATH", path.as_os_str()),
            ("PWF_SESSION", "3f9c2e:claude:ALP-0001".as_ref()),
            ("CLAUDE_CODE_SESSION_ID", "conversation-1".as_ref()),
        ],
    )?;

    let task = wait_for(
        &mut mcp,
        "task_get",
        &json!({"id": "ALP-0001", "body": false}),
        |text| text.contains("(this agent)"),
    )?;
    assert!(task.contains("claimed_by: claude since "), "{task}");
    assert!(task.contains("(this agent)"), "{task}");
    let record: serde_json::Value =
        serde_json::from_str(&fixture.pwf(&["task", "get", "ALP-0001", "--long=json"])?)?;
    assert_eq!(record["claim"]["session_id"], "3f9c2e");
    assert_eq!(record["claim"]["conversation_id"], "conversation-1");

    fs::write(&head, "bbbbbbbbbbbb\n")?;
    fixture.crash_server()?;
    fixture.start_server()?;
    let task = wait_for(
        &mut mcp,
        "task_get",
        &json!({"id": "ALP-0001", "body": false}),
        |text| text.contains("(this agent)"),
    )?;
    assert!(task.contains("claimed_by: claude since "), "{task}");
    mcp.close()?;
    let mut mcp = fixture.mcp_with(
        &fixture.path(""),
        &[
            ("PATH", path.as_os_str()),
            ("CLAUDE_CODE_SESSION_ID", "conversation-1".as_ref()),
        ],
    )?;
    wait_for(
        &mut mcp,
        "task_get",
        &json!({"id": "ALP-0001", "body": false}),
        |text| text.contains("(this agent)"),
    )?;
    assert_eq!(
        mcp.ok(
            "task_update",
            &json!({"id": "ALP-0001", "status": "done", "report": "Shipped."})
        )?,
        "ALP-0001 [done] Dispatched work\n"
    );
    let task = mcp.ok("task_get", &json!({"id": "ALP-0001", "body": false}))?;
    assert!(
        task.contains("commits: aaaaaaaaaaaa..bbbbbbbbbbbb\n"),
        "{task}"
    );
    assert!(!task.contains("claimed_by:"), "{task}");
    Ok(())
}

#[test]
fn codex_threads_pwf_launched_claim_their_tasks_through_a_shared_child() -> anyhow::Result<()> {
    let fixture = Fixture::with_server()?;
    let project = fixture.add_project("ALP", "Alpha")?;
    for title in ["Dispatched work", "Claimed later", "Unrelated work"] {
        fixture.pwf(&["task", "add", "ALP", title])?;
    }
    let association = fixture.path("xdg-state/pwf/agent-sessions/codex/thread-launched.json");
    fs::create_dir_all(
        association
            .parent()
            .context("association has a directory")?,
    )?;
    fs::write(
        &association,
        r#"{"launch":"3f9c2e:codex:ALP-0001","base_commit":null}"#,
    )?;
    // Codex's shared app-server daemon started this child for another terminal, so it carries
    // no PWF_SESSION, and serves every thread of that daemon.
    let mut shared = fixture.mcp_as("codex-mcp-client", &project.source, &[])?;
    let thread = |id: &str| json!({"threadId": id, "sessionId": id});
    let claim_of = |id: &str| -> anyhow::Result<serde_json::Value> {
        let record: serde_json::Value =
            serde_json::from_str(&fixture.pwf(&["task", "get", id, "--long=json"])?)?;
        Ok(record["claim"].clone())
    };

    let outcome = shared.call_with_meta(
        "task_get",
        &json!({"id": "ALP-0001", "body": false}),
        &thread("thread-launched"),
    )?;
    ensure!(!outcome.is_error, "{}", outcome.text);
    assert!(outcome.text.contains("(this agent)"), "{}", outcome.text);
    let other = shared.call_with_meta(
        "task_claim",
        &json!({"id": "ALP-0001", "release": true}),
        &thread("thread-elsewhere"),
    )?;
    assert!(
        other.text.contains("not claimed by this agent"),
        "{}",
        other.text
    );
    assert_eq!(claim_of("ALP-0001")?["agent"], "codex");
    assert_eq!(claim_of("ALP-0001")?["session_id"], "3f9c2e");

    let claimed = shared.call_with_meta(
        "task_claim",
        &json!({"id": "ALP-0002"}),
        &thread("thread-launched"),
    )?;
    ensure!(!claimed.is_error, "{}", claimed.text);
    assert_eq!(claim_of("ALP-0002")?["session_id"], "3f9c2e");
    let claimed = shared.call_with_meta(
        "task_claim",
        &json!({"id": "ALP-0003"}),
        &thread("thread-elsewhere"),
    )?;
    ensure!(!claimed.is_error, "{}", claimed.text);
    assert_eq!(claim_of("ALP-0003")?["agent"], "codex");
    assert_eq!(claim_of("ALP-0003")?["session_id"], serde_json::Value::Null);
    Ok(())
}

#[cfg(unix)]
#[test]
fn codex_claims_record_commits_in_the_callers_checkout() -> anyhow::Result<()> {
    use std::os::unix::fs::PermissionsExt as _;

    let fixture = Fixture::with_server()?;
    let project = fixture.add_project("ALP", "Alpha")?;
    for title in ["Dispatched work", "Other checkout"] {
        fixture.pwf(&["task", "add", "ALP", title])?;
    }
    let associations = fixture.path("xdg-state/pwf/agent-sessions/codex");
    fs::create_dir_all(&associations)?;
    fs::write(
        associations.join("main-thread.json"),
        json!({"launch": "3f9c2e:codex:ALP-0001", "working_directory": project.source}).to_string(),
    )?;
    let bin = fixture.path("bin");
    fs::create_dir_all(&bin)?;
    fs::write(bin.join("git"), "#!/bin/sh\n/bin/cat head\n")?;
    fs::set_permissions(bin.join("git"), fs::Permissions::from_mode(0o755))?;
    let checkout = fixture.path("other");
    fs::create_dir(&checkout)?;
    fs::write(project.source.join("head"), "aaaaaaaaaaaa")?;
    fs::write(checkout.join("head"), "bbbbbbbbbbbb")?;
    let mut shared = fixture.mcp_as(
        "codex-mcp-client",
        &fixture.path(""),
        &[("PATH", bin.as_os_str())],
    )?;
    let main = json!({"threadId": "main-thread"});
    let child = json!({"threadId": "child", "sessionId": "main-thread"});
    let other = json!({
        "threadId": "other",
        "x-codex-turn-metadata": {"workspaces": {(checkout.to_string_lossy().as_ref()): {}}}
    });
    let found = shared.call_with_meta("task_find", &json!({}), &child)?;
    assert!(found.text.starts_with("scope: ALP "), "{}", found.text);
    let claimed = shared.call_with_meta("task_claim", &json!({"id":"alp2"}), &other)?;
    ensure!(!claimed.is_error, "{}", claimed.text);
    fs::write(project.source.join("head"), "cccccccccccc")?;
    fs::write(checkout.join("head"), "dddddddddddd")?;
    for (id, meta, commits) in [
        ("alp1", main, "aaaaaaaaaaaa..cccccccccccc"),
        ("alp2", other, "bbbbbbbbbbbb..dddddddddddd"),
    ] {
        let done = shared.call_with_meta(
            "task_update",
            &json!({"id":id,"status":"done","report":"Completed."}),
            &meta,
        )?;
        ensure!(!done.is_error, "{}", done.text);
        let task = shared.ok("task_get", &json!({"id":id}))?;
        assert!(task.contains(commits), "{task}");
    }
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn unloading_a_codex_thread_releases_its_claims_and_resume_restores_the_dispatch()
-> anyhow::Result<()> {
    let fixture = Fixture::with_server()?;
    let project = fixture.add_project("ALP", "Alpha")?;
    for title in ["Dispatched", "Manual", "Independent"] {
        fixture.pwf(&["task", "add", "ALP", title])?;
    }
    let associations = fixture.path("xdg-state/pwf/agent-sessions/codex");
    fs::create_dir_all(&associations)?;
    fs::write(
        associations.join("first.json"),
        r#"{"launch":"3f9c2e:codex:ALP-0001"}"#,
    )?;
    let locks = fixture.path("home/.codex/thread-writer-locks");
    fs::create_dir_all(&locks)?;
    let first = fs::File::create(locks.join("first.lock"))?;
    first.lock()?;
    let second = fs::File::create(locks.join("second.lock"))?;
    second.lock()?;
    let mut shared = fixture.mcp_as("codex-mcp-client", &project.source, &[])?;
    let mut observer = fixture.mcp(&project.source)?;
    let thread = json!({"threadId": "first"});
    for (id, meta) in [
        ("alp2", thread.clone()),
        ("alp3", json!({"threadId": "second"})),
    ] {
        let claim = shared.call_with_meta("task_claim", &json!({"id":id}), &meta)?;
        ensure!(!claim.is_error, "{}", claim.text);
    }
    let running = json!({"running":true});
    wait_for(&mut observer, "task_find", &running, |text| {
        text.contains("ALP-0001") && text.contains("ALP-0002") && text.contains("ALP-0003")
    })?;
    first.unlock()?;
    wait_for(&mut observer, "task_find", &running, |text| {
        !text.contains("ALP-0001") && !text.contains("ALP-0002") && text.contains("ALP-0003")
    })?;
    first.lock()?;
    let resumed = shared.call_with_meta("task_get", &json!({"id":"alp1"}), &thread)?;
    assert!(resumed.text.contains("(this agent)"), "{}", resumed.text);
    Ok(())
}

#[test]
fn resumed_sessions_respect_other_owners_and_closed_tasks() -> anyhow::Result<()> {
    let fixture = Fixture::with_server()?;
    let project = fixture.add_project("ALP", "Alpha")?;
    for title in ["Reassigned work", "Finished work", "Continuing work"] {
        fixture.pwf(&["task", "add", "ALP", title])?;
    }
    let environment = [
        (
            "PWF_SESSION",
            "3f9c2e:claude:ALP-0001,ALP-0002,ALP-0003".as_ref(),
        ),
        ("CLAUDE_CODE_SESSION_ID", "conversation-1".as_ref()),
    ];
    let mut owner = fixture.mcp_with(&project.source, &environment)?;
    wait_for(
        &mut owner,
        "task_get",
        &json!({"id": "ALP-0003", "body": false}),
        |text| text.contains("(this agent)"),
    )?;
    owner.close()?;

    let mut successor = fixture.mcp(&project.source)?;
    wait_for(
        &mut successor,
        "task_find",
        &json!({"running": true}),
        |text| text.ends_with("no matching tasks\n"),
    )?;
    successor.ok("task_claim", &json!({"id": "ALP-0001"}))?;
    successor.ok("task_update", &json!({"id": "ALP-0002", "status": "done"}))?;

    // A restarted MCP child can retain PWF_SESSION even though dispatch consent is old.
    let mut resumed = fixture.mcp_with(&project.source, &environment)?;
    wait_for(
        &mut resumed,
        "task_get",
        &json!({"id": "ALP-0003", "body": false}),
        |text| text.contains("(this agent)"),
    )?;
    let task = successor.ok("task_get", &json!({"id": "ALP-0001", "body": false}))?;
    assert!(task.contains("(this agent)"), "{task}");
    let task = resumed.ok("task_get", &json!({"id": "ALP-0002", "body": false}))?;
    assert!(task.contains("[done]"), "{task}");
    assert!(!task.contains("claimed_by:"), "{task}");
    let running = fixture.pwf(&["ls", "--running"])?;
    assert!(
        running.contains("Reassigned work (running: contract-test)"),
        "{running}"
    );
    assert!(
        running.contains("Continuing work (running: claude)"),
        "{running}"
    );
    assert!(!running.contains("ALP-0002"), "{running}");
    Ok(())
}

#[test]
fn task_get_names_where_the_plan_and_documents_belong() -> anyhow::Result<()> {
    let fixture = Fixture::with_server()?;
    let project = fixture.add_project("ALP", "Alpha")?;
    let mut mcp = fixture.mcp(&project.source)?;
    let created = mcp.ok("task_add", &json!({"title": "Planned work"}))?;
    let task_file = std::path::PathBuf::from(created_path(&created)?);
    let directory = task_file.parent().context("task directory")?;

    let task = mcp.ok("task_get", &json!({"id": "ALP-0001"}))?;
    assert!(
        task.contains(&format!(
            "plan: {} (not created)\ndocs: {}/ (not created)\n",
            directory.join("ALP-0001.plan.md").display(),
            directory.join("ALP-0001").display()
        )),
        "{task}"
    );

    fs::write(directory.join("ALP-0001.plan.md"), "# Plan\n")?;
    fs::create_dir(directory.join("ALP-0001"))?;
    let task = mcp.ok("task_get", &json!({"id": "ALP-0001"}))?;
    assert!(
        task.contains(&format!(
            "plan: {}\ndocs: {}/\n",
            directory.join("ALP-0001.plan.md").display(),
            directory.join("ALP-0001").display()
        )),
        "{task}"
    );
    assert_eq!(
        mcp.ok("task_find", &json!({}))?,
        "scope: ALP (working directory)\nALP-0001 [active, medium] Planned work\n"
    );
    Ok(())
}

#[test]
fn a_duplicated_task_id_leaves_task_add_and_the_other_tasks_working() -> anyhow::Result<()> {
    let fixture = Fixture::with_server()?;
    let project = fixture.add_project("ALP", "Alpha")?;
    let mut mcp = fixture.mcp(&project.source)?;
    mcp.ok("task_add", &json!({"title": "First"}))?;
    mcp.ok("task_add", &json!({"title": "Second"}))?;
    let original = fixture.path("tasks/Alpha/ALP-0001.md");
    let stale = fixture.path("tasks/Alpha/stale-copy.md");
    fs::copy(&original, &stale)?;

    let created = mcp.ok("task_add", &json!({"title": "Third"}))?;
    assert_eq!(
        created,
        format!(
            "ALP-0003 created: {}\n",
            fixture.path("tasks/Alpha/ALP-0003.md").display()
        )
    );
    let listed = mcp.ok("task_find", &json!({"flat": true}))?;
    assert!(
        listed.contains("ALP-0002") && listed.contains("ALP-0003") && !listed.contains("ALP-0001"),
        "{listed}"
    );
    let found = mcp.ok("task_find", &json!({"query": "Second"}))?;
    assert!(found.contains("ALP-0002"), "{found}");
    let updated = mcp.ok(
        "task_update",
        &json!({"id": "ALP-0002", "title": "Second, renamed"}),
    )?;
    assert_eq!(updated, "ALP-0002 [active] Second, renamed\n");
    let ambiguous = mcp.call("task_get", &json!({"id": "ALP-0001"}))?;
    assert!(
        ambiguous.is_error
            && ambiguous.text.contains(&original.display().to_string())
            && ambiguous.text.contains(&stale.display().to_string()),
        "{ambiguous:?}"
    );
    Ok(())
}

#[test]
fn malformed_task_metadata_keeps_paths_and_live_claims_readable() -> anyhow::Result<()> {
    let fixture = Fixture::with_server()?;
    let project = fixture.add_project("ALP", "Alpha")?;
    let mut mcp = fixture.mcp(&project.source)?;
    let created = mcp.ok(
        "task_add",
        &json!({"title": "Repair metadata", "body": "Saved body", "group": "release_prep"}),
    )?;
    let task_file = fixture.path("tasks/Alpha/ALP-0001.md");
    assert!(created.contains(&task_file.display().to_string()));
    mcp.ok("task_claim", &json!({"id": "ALP-0001"}))?;
    let source = fs::read_to_string(&task_file)?;
    fs::write(
        &task_file,
        source.replacen("\n---\n", "\npriority: invalid\n---\n", 1),
    )?;

    let task = mcp.ok("task_get", &json!({"id": "ALP-0001", "body": false}))?;
    assert!(task.contains("metadata: "), "{task}");
    assert!(task.contains("claimed_by: contract-test since "), "{task}");
    assert!(task.contains(" (this agent)\n"), "{task}");
    assert!(task.contains("group: release_prep\n"), "{task}");
    assert!(
        task.contains(&format!("file: {}\n", task_file.display())),
        "{task}"
    );
    assert!(
        task.contains(&format!(
            "plan: {} (not created)\ndocs: {}/ (not created)\n",
            fixture.path("tasks/Alpha/ALP-0001.plan.md").display(),
            fixture.path("tasks/Alpha/ALP-0001").display(),
        )),
        "{task}"
    );
    assert!(!task.contains("Saved body"), "{task}");
    Ok(())
}

#[test]
fn task_get_inspects_large_bodies_and_repairable_metadata() -> anyhow::Result<()> {
    let fixture = Fixture::with_server()?;
    let project = fixture.add_project("ALP", "Alpha")?;
    let mut mcp = fixture.mcp(&project.source)?;
    let path = fixture.path("tasks/Alpha/ALP-0001.md");
    let body = "Large body\n".repeat(300_000);
    for priority in ["high", "invalid"] {
        fs::write(
            &path,
            format!(
                "---\nid: ALP-0001\ntitle: Large task\nstatus: active\npriority: {priority}\n---\n{body}"
            ),
        )?;
        let header = mcp.ok("task_get", &json!({"id": "ALP-0001", "body": false}))?;
        assert!(
            header.starts_with("ALP-0001 [active] Large task\n"),
            "{header}"
        );
        assert!(!header.contains("Large body"), "{header}");
        assert!(
            header.contains("plan: ") && header.contains("docs: "),
            "{header}"
        );
        assert_eq!(
            header.contains("metadata: "),
            priority == "invalid",
            "{header}"
        );
        let full = mcp.ok("task_get", &json!({"id": "ALP-0001"}))?;
        assert!(full.ends_with(&body));
    }
    Ok(())
}

#[cfg(unix)]
#[test]
fn task_claim_stops_git_when_commit_lookup_times_out() -> anyhow::Result<()> {
    use std::{os::unix::fs::PermissionsExt as _, process::Command};

    let fixture = Fixture::with_server()?;
    let project = fixture.add_project("ALP", "Alpha")?;
    let git_directory = fixture.path("git-bin");
    fs::create_dir(&git_directory)?;
    let git = git_directory.join("git");
    fs::write(
        &git,
        "#!/bin/sh\nprintf '%s\\n' \"$$\" > \"$PWF_GIT_PID_FILE\"\nexec /bin/sleep 60\n",
    )?;
    fs::set_permissions(&git, fs::Permissions::from_mode(0o755))?;
    let pid_file = fixture.path("git.pid");
    let mut mcp = fixture.mcp_with(
        &project.source,
        &[
            ("PATH", git_directory.as_os_str()),
            ("PWF_GIT_PID_FILE", pid_file.as_os_str()),
        ],
    )?;
    mcp.ok("task_add", &json!({"title": "Work without a Git baseline"}))?;
    let claimed = mcp.ok("task_claim", &json!({"id": "ALP-0001"}))?;
    let pid = fs::read_to_string(&pid_file)?;
    let pid = pid.trim();
    let deadline = Instant::now() + Duration::from_secs(2);
    let stopped = loop {
        let running = Command::new("kill")
            .args(["-0", pid])
            .stderr(std::process::Stdio::null())
            .status()?
            .success();
        if !running {
            break true;
        }
        if Instant::now() >= deadline {
            break false;
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    if !stopped {
        Command::new("kill").args(["-KILL", pid]).status()?;
    }
    ensure!(stopped, "Git process {pid} survived its lookup timeout");
    assert_eq!(claimed, "ALP-0001 claimed by contract-test\n");
    Ok(())
}

#[cfg(unix)]
#[test]
fn cancelling_a_pending_claim_stops_git_and_leaves_the_task_available() -> anyhow::Result<()> {
    use std::{os::unix::fs::PermissionsExt as _, process::Command};

    let fixture = Fixture::with_server()?;
    let project = fixture.add_project("ALP", "Alpha")?;
    let git_directory = fixture.path("git-bin");
    fs::create_dir(&git_directory)?;
    let git = git_directory.join("git");
    fs::write(
        &git,
        "#!/bin/sh\nprintf '%s\\n' \"$$\" > \"$PWF_GIT_PID_FILE\"\n\
         while [ ! -f \"$PWF_GIT_CONTINUE\" ]; do /bin/sleep 0.02; done\n\
         printf 'aaaaaaaaaaaa\\n'\n",
    )?;
    fs::set_permissions(&git, fs::Permissions::from_mode(0o755))?;
    let pid_file = fixture.path("git.pid");
    let continue_file = fixture.path("git.continue");
    let mut owner = fixture.mcp_with(
        &project.source,
        &[
            ("PATH", git_directory.as_os_str()),
            ("PWF_GIT_PID_FILE", pid_file.as_os_str()),
            ("PWF_GIT_CONTINUE", continue_file.as_os_str()),
        ],
    )?;
    owner.ok("task_add", &json!({"title": "Cancelled work"}))?;
    let request_id = owner.begin_request(
        "tools/call",
        &json!({"name": "task_claim", "arguments": {"id": "ALP-0001"}}),
    )?;
    let deadline = Instant::now() + Duration::from_secs(2);
    let pid = loop {
        if let Ok(source) = fs::read_to_string(&pid_file)
            && let Ok(pid) = source.trim().parse::<u32>()
        {
            break pid.to_string();
        }
        ensure!(
            Instant::now() < deadline,
            "claim did not start its Git lookup"
        );
        std::thread::sleep(Duration::from_millis(10));
    };
    let pid = pid.as_str();
    owner.cancel_request(request_id)?;
    let running = || -> std::io::Result<bool> {
        Ok(Command::new("kill")
            .args(["-0", pid])
            .stderr(std::process::Stdio::null())
            .status()?
            .success())
    };
    let deadline = Instant::now() + Duration::from_secs(2);
    while running()? && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    let stopped = !running()?;
    if !stopped {
        Command::new("kill").args(["-KILL", pid]).status()?;
    }
    ensure!(stopped, "cancelled claim left Git process {pid} running");
    fs::write(&continue_file, "continue")?;
    let task = owner.ok("task_get", &json!({"id": "ALP-0001", "body": false}))?;
    assert!(!task.contains("claimed_by:"), "{task}");
    let mut successor = fixture.mcp(&project.source)?;
    assert_eq!(
        successor.ok("task_claim", &json!({"id": "ALP-0001"}))?,
        "ALP-0001 claimed by contract-test\n"
    );
    Ok(())
}

#[cfg(unix)]
#[test]
fn cancelling_a_registered_claim_request_keeps_the_held_claim() -> anyhow::Result<()> {
    let fixture = Fixture::with_server()?;
    let project = fixture.add_project("ALP", "Alpha")?;
    let mut owner = fixture.mcp(&project.source)?;
    owner.ok("task_add", &json!({"title": "Registered work"}))?;
    let request_id = owner.begin_request(
        "tools/call",
        &json!({"name": "task_claim", "arguments": {"id": "ALP-0001"}}),
    )?;
    wait_for(
        &mut owner,
        "task_get",
        &json!({"id": "ALP-0001", "body": false}),
        |task| task.contains(" (this agent)\n"),
    )?;
    owner.cancel_request(request_id)?;
    let mut observer = fixture.mcp(&project.source)?;
    let result = observer.ok("task_claim", &json!({"id": "ALP-0001"}))?;
    assert!(
        result.starts_with("ALP-0001 is claimed by contract-test since "),
        "{result}"
    );
    Ok(())
}
