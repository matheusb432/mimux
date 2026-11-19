#![cfg(test)]

//! Exercises the Lua file getter and its release child against an isolated pwf-server.

#[path = "plugin/support.rs"]
mod support;

use std::{
    fs,
    process::{Command, Stdio},
};

use anyhow::Context as _;
use serde_json::{Value, json};
use support::{Fixture, release_binary};

fn summaries(listing: &Value) -> anyhow::Result<Vec<String>> {
    let mut entries = listing["value"]["names"]
        .as_array()
        .with_context(|| format!("listing has no names: {listing}"))?
        .iter()
        .filter_map(Value::as_str)
        .filter_map(|entry| entry.splitn(3, '\t').nth(2))
        .map(|summary| summary.replace('\t', " "))
        .collect::<Vec<_>>();
    entries.sort();
    Ok(entries)
}

#[test]
fn registration_and_setup_leave_the_plugin_idle() -> anyhow::Result<()> {
    let fixture = Fixture::without_server()?;
    let result = fixture.run_lua_without_setup(
        fixture.directory(),
        r#"
        local channels = vim.api.nvim_list_chans()
        vim.cmd("runtime plugin/pwf.lua")
        vim.cmd("runtime plugin/pwf.lua")
        assert(vim.fn.exists(":Pwf") == 2)
        assert(vim.fn.maparg("<Plug>(pwf-tasks)", "n") ~= "")
        assert(vim.fn.maparg("<Plug>(pwf-notes)", "n") ~= "")
        assert(package.loaded["pwf"] == nil)
        require("pwf").setup({ cmd = { "unavailable-pwf-nvim" } })
        for _, name in ipairs({ "pwf.client", "pwf.records", "pwf.picker", "fzf-lua" }) do
          assert(package.loaded[name] == nil, name .. " loaded before invocation")
        end
        assert(vim.deep_equal(channels, vim.api.nvim_list_chans()))
        return true
    "#,
    )?;
    assert_eq!(result, true);
    Ok(())
}

#[test]
fn requests_release_children_and_deadline_timers() -> anyhow::Result<()> {
    let fixture = Fixture::with_server()?;
    let result = fixture.run_lua(fixture.directory(), include_str!("plugin/lifecycle.lua"))?;
    assert_eq!(result, true);
    Ok(())
}

#[test]
fn missing_picker_dependency_does_not_start_a_child() -> anyhow::Result<()> {
    let fixture = Fixture::without_server()?;
    let result = fixture.run_lua(
        fixture.directory(),
        r#"
        package.preload["fzf-lua"] = function() error("fzf-lua unavailable") end
        local messages = {}
        vim.notify = function(message) table.insert(messages, message) end
        vim.cmd("runtime plugin/pwf.lua")
        vim.cmd("Pwf")
        assert(package.loaded["pwf.client"] == nil)
        assert(package.loaded["pwf.records"] == nil)
        return messages
    "#,
    )?;
    assert_eq!(result, json!(["pwf: the picker requires fzf-lua"]));
    Ok(())
}

#[test]
fn combines_tasks_and_notes_with_project_and_status_filters() -> anyhow::Result<()> {
    let fixture = Fixture::with_server()?;
    let alpha = fixture.add_project("ALP", "alpha")?;
    let beta = fixture.add_project("BET", "beta")?;
    let paused = fixture.add_project("PAU", "paused")?;
    let active = fixture.add_task(&alpha, "active alpha")?;
    let done = fixture.add_task(&alpha, "done alpha")?;
    let backlog = fixture.add_task(&alpha, "backlog alpha")?;
    let cancelled = fixture.add_task(&alpha, "cancelled alpha")?;
    fixture.pwf(&["task", "done", &done])?;
    fixture.pwf(&["task", "backlog", &backlog])?;
    fixture.pwf(&["task", "cancel", &cancelled, "-r", "no longer needed"])?;
    fixture.add_task(&beta, "beta task")?;
    fixture.add_task(&paused, "paused task")?;
    for id in ["ALP", "BET", "PAU"] {
        fixture.pwf(&["note", "add", id, "project note"])?;
    }
    fixture.pwf(&["project", "pause", "PAU"])?;
    let result = fixture.run_lua(&alpha.source, r#"
        local records = require("pwf.records")
        local result = {}
        for _, status in ipairs({ "active", "done", "backlog", "cancelled", "all" }) do
          result[status] = await(function(done)
            records.list({context_paths = records.context_paths(), status = status, limit = 100}, done)
          end)
        end
        result.global = await(function(done) records.list({status = "all", limit = 100}, done) end)
        result.fallback = await(function(done)
          records.list({context_paths = { "/not-a-project" }, status = "all", limit = 100}, done)
        end)
        return result
    "#)?;
    for (status, id, title, suffix) in [
        ("active", &active, "active", ""),
        ("done", &done, "done", " [done]"),
        ("backlog", &backlog, "backlog", " [backlog]"),
        ("cancelled", &cancelled, "cancelled", " [cancelled]"),
    ] {
        assert_eq!(
            summaries(&result[status])?,
            [
                format!("{id} {title} alpha{suffix}"),
                "ALP-NOTE-0001 project note".to_string()
            ]
        );
        assert_eq!(result[status]["value"]["project"], "ALP");
    }
    assert_eq!(summaries(&result["all"])?.len(), 5);
    assert_eq!(summaries(&result["global"])?.len(), 7);
    assert_eq!(result["global"]["value"], result["fallback"]["value"]);
    assert_eq!(result["global"]["value"].get("project"), None);
    Ok(())
}

#[test]
fn record_cap_counts_hidden_tasks_and_notes() -> anyhow::Result<()> {
    let fixture = Fixture::with_server()?;
    let alpha = fixture.add_project("ALP", "alpha")?;
    for title in ["first", "second", "third"] {
        fixture.add_task(&alpha, title)?;
        fixture.pwf(&["note", "add", "ALP", title])?;
    }
    let result = fixture.run_lua(&alpha.source, r#"
        local records = require("pwf.records")
        local function list(limit) return await(function(done) records.list({status = "active", limit = limit}, done) end) end
        return { capped = list(2), raised = list(4) }
    "#)?;
    assert_eq!(summaries(&result["capped"])?.len(), 4);
    assert_eq!(result["capped"]["value"]["hidden"], 2);
    assert_eq!(summaries(&result["raised"])?.len(), 6);
    assert_eq!(result["raised"]["value"]["hidden"], 0);
    Ok(())
}

#[test]
fn picker_hard_cap_skips_unselected_files_and_preserves_renamed_tasks() -> anyhow::Result<()> {
    let fixture = Fixture::with_server()?;
    let alpha = fixture.add_project("ALP", "alpha")?;
    let first = fixture.add_task(&alpha, "first")?;
    let first_path = fixture.task_path(&first)?;
    let directory = first_path.parent().context("task directory missing")?;
    for number in 1..=60 {
        let id = format!("ALP-{number:04}");
        let mut source =
            format!("---\nid: {id}\ntitle: Task {number}\nstatus: active\n---\n").into_bytes();
        source.extend_from_slice(if number <= 10 {
            b"\xff"
        } else {
            b"Selected body"
        });
        fs::write(directory.join(format!("{id}.md")), source)?;
    }
    let renamed = directory.join("renamed task.md");
    fs::rename(directory.join("ALP-0060.md"), &renamed)?;
    fixture.wait_task_path(&alpha.source, "ALP-0060", &renamed)?;
    let result = fixture.run_lua(
        &alpha.source,
        r#"
        local records = require("pwf.records")
        local config = require("pwf").config
        assert(config.task_limit == 50)
        require("pwf").setup(vim.tbl_extend("force", config, { task_limit = 5000 }))
        assert(require("pwf").config.task_limit == 50)
        return await(function(done) records.list({ status = "active", limit = 5000 }, done) end)
    "#,
    )?;
    let entries = summaries(&result)?;
    assert_eq!(entries.len(), 50);
    assert_eq!(result["value"]["hidden"], 10);
    assert_eq!(entries.first().unwrap(), "ALP-0011 Task 11");
    assert_eq!(entries.last().unwrap(), "ALP-0060 Task 60");
    assert_eq!(
        result["value"]["files"]["ALP-0060"],
        renamed.to_string_lossy().as_ref()
    );
    assert_eq!(result["value"]["contents"].as_array().unwrap().len(), 50);
    Ok(())
}

#[test]
fn content_rows_share_the_listing_and_open_the_real_file_at_the_matching_line() -> anyhow::Result<()>
{
    let fixture = Fixture::with_server()?;
    let alpha = fixture.add_project("ALP", "alpha space")?;
    fixture.add_project("BET", "beta")?;
    let active = fixture.add_task(&alpha, "frontmatter-only")?;
    fixture.pwf(&["note", "add", "ALP", "note / note-body-needle"])?;
    let original = fixture.task_path(&active)?;
    let directory = original.parent().context("task has no parent")?;
    let renamed = directory.join("renamed 'task.md");
    let source = format!(
        "{}\npré body-only-needle\nshell $(pwd) ' -- literal\n",
        fs::read_to_string(&original)?
    )
    .replace('\n', "\r\n");
    fs::write(&renamed, &source)?;
    fs::remove_file(&original)?;
    for name in [
        "ALP-9999.plan.md",
        "alpha space.md",
        "alpha space.backup.md",
    ] {
        fs::write(directory.join(name), "excluded-body-needle\n")?;
    }
    fs::create_dir(directory.join("nested"))?;
    fs::write(
        directory.join("nested/ALP-NOTE-9999.md"),
        "excluded-body-needle\n",
    )?;
    fs::write(directory.join(".gitignore"), "*.md\n")?;
    fixture.wait_task_path(&alpha.source, &active, &renamed)?;
    let result = fixture.run_lua(&alpha.source, include_str!("plugin/records.lua"))?;
    let names = result["listing"]["value"]["names"]
        .as_array()
        .context("missing names")?;
    let contents = result["listing"]["value"]["contents"]
        .as_array()
        .context("missing contents")?;
    let line = source
        .lines()
        .position(|line| line == "pré body-only-needle")
        .unwrap()
        + 1;
    assert!(contents.contains(&json!(format!(
        "{active}\t{line}\t{active}:{line} pré body-only-needle"
    ))));
    assert!(
        names
            .iter()
            .any(|entry| { entry.as_str().unwrap().contains("ALP-NOTE-0001\tnote") })
    );
    assert!(
        contents
            .iter()
            .any(|entry| entry.as_str().unwrap().contains("ALP-NOTE-0001:")
                && entry.as_str().unwrap().contains("note-body-needle"))
    );
    assert!(contents.iter().any(|entry| {
        entry
            .as_str()
            .unwrap()
            .contains("shell $(pwd) ' -- literal")
    }));
    assert!(
        !contents
            .iter()
            .any(|entry| entry.as_str().unwrap().contains("excluded-body-needle"))
    );
    assert!(
        !contents
            .iter()
            .any(|entry| entry.as_str().unwrap().contains("frontmatter-only"))
    );
    assert!(names.iter().all(|entry| {
        let entry = entry.as_str().unwrap();
        ["body-only-needle", "[task]", "[note]"]
            .iter()
            .all(|text| !entry.contains(text))
    }));
    assert!(
        contents
            .iter()
            .all(|entry| !entry.as_str().unwrap().contains("[content]"))
    );
    assert_eq!(result["opened"], json!(renamed));
    assert_eq!(result["cursor"], json!([line, 0]));
    assert_eq!(result["scoped"]["value"]["project"], "ALP");
    assert!(result["protected"].as_str().unwrap().contains("E37"));
    assert_eq!(result["unsaved"], "unsaved text");
    assert!(
        result["missing"]
            .as_str()
            .unwrap()
            .contains("no longer available")
    );
    assert_eq!(result["cwd_unchanged"], true);
    assert_eq!(fs::read_to_string(renamed)?, source);
    Ok(())
}

#[test]
fn picker_searches_task_ids_and_switches_to_contents_with_ctrl_g() -> anyhow::Result<()> {
    let fixture = Fixture::with_server()?;
    let alpha = fixture.add_project("NOVA", "alpha")?;
    let task = fixture.add_task(&alpha, "title-only-needle")?;
    for _ in 2..=12 {
        fixture.add_task(&alpha, "other task")?;
    }
    let beta = fixture.add_project("BET", "beta")?;
    fixture.add_task(&beta, "nova1 title-only-needle")?;
    fixture.pwf(&["note", "add", "NOVA", "nova1 note-body-needle"])?;
    let task_path = fixture.task_path(&task)?;
    let mut source = fs::read_to_string(&task_path)?;
    source.push_str("body-only-needle\nnova1 body match\n");
    fs::write(task_path, source)?;
    let result = fixture.run_lua(&alpha.source, include_str!("plugin/picker.lua"))?;
    let views = result.as_array().context("missing picker views")?;
    for query in ["nova1", "NoVa1", "NOVA-0001", "nova-1", "nova0001"] {
        let matches = views[0]["queries"][query].as_array().unwrap();
        assert!(
            matches[0].as_str().unwrap().starts_with("NOVA-0001\t"),
            "{query}: {matches:?}"
        );
        assert!(matches.iter().all(|entry| {
            let entry = entry.as_str().unwrap();
            entry.starts_with("NOVA-") && !entry.contains("NOTE")
        }));
    }
    assert_eq!(views[0]["queries"]["nova"].as_array().unwrap().len(), 12);
    assert!(
        views[0]["queries"]["nova12"][0]
            .as_str()
            .unwrap()
            .starts_with("NOVA-0012\t")
    );
    assert_eq!(views[0]["queries"]["12"].as_array().unwrap().len(), 1);
    for query in ["title-only-needle", "body-only-needle", "note-body-needle"] {
        assert_eq!(views[0]["queries"][query], json!([]));
    }
    assert_eq!(
        views[1]["queries"]["body-only-needle"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        views[1]["queries"]["note-body-needle"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert!(
        views[0]["entries"]
            .to_string()
            .contains("title-only-needle")
    );
    assert!(!views[0]["entries"].to_string().contains("body-only-needle"));
    assert!(views[1]["entries"].to_string().contains("body-only-needle"));
    assert!(
        !views[1]["entries"]
            .to_string()
            .contains("title-only-needle")
    );
    assert_eq!(views[1]["query"], "needle");
    assert!(views[1]["prompt"].as_str().unwrap().contains("Content"));
    assert_eq!(views[2]["entries"], views[0]["entries"]);
    assert_eq!(views[2]["query"], "body-only-needle");
    assert_eq!(views[3]["query"], "nova1");
    assert!(views[3]["title"].as_str().unwrap().contains("NOVA"));
    Ok(())
}

#[test]
fn folded_rows_find_members_and_open_them_in_nested_pickers() -> anyhow::Result<()> {
    let fixture = Fixture::with_server()?;
    let alpha = fixture.add_project("NOVA", "alpha")?;
    let blocker = fixture.add_task(&alpha, "parse the input")?;
    for title in ["draft the notes", "tag the build"] {
        fixture.pwf(&["task", "add", "NOVA", title, "--group", "release_prep"])?;
    }
    fixture.pwf(&["task", "add", "NOVA", "write the importer", "-b", &blocker])?;
    let result = fixture.run_lua(&alpha.source, include_str!("plugin/folds.lua"))?;
    let views = result["views"].as_array().context("missing picker views")?;
    let entries = views[0]["entries"]
        .as_array()
        .context("missing entries")?
        .iter()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>();
    assert_eq!(entries.len(), 2, "{entries:?}");
    assert_eq!(
        entries[0],
        "fold:NOVA-0001\t1\tNOVA-0001\t⏵ parse the input (+1 blocked)\t\x1b[2mNOVA-0004\x1b[22m"
    );
    assert!(
        entries[1].starts_with("group:NOVA:release_prep\t1\tNOVA-0002\t\x1b[38;2;"),
        "{entries:?}"
    );
    let first = |query: &str| views[0]["queries"][query][0].as_str().unwrap_or_default();
    assert!(first("nova4").starts_with("fold:NOVA-0001\t"));
    assert!(first("nova1").starts_with("fold:NOVA-0001\t"));
    assert!(first("nova2").starts_with("group:NOVA:release_prep\t"));
    assert_eq!(views[0]["queries"]["importer"], json!([]));

    assert!(
        views[1]["title"]
            .as_str()
            .unwrap()
            .contains(" · release_prep · IDs")
    );
    assert_eq!(views[1]["query"], "nova2");
    assert_eq!(views[1]["entries"].as_array().unwrap().len(), 2);
    assert!(
        views[1]["queries"]["nova2"][0]
            .as_str()
            .unwrap()
            .starts_with("NOVA-0002\t")
    );
    assert!(
        views[1]["queries"]["nova3"][0]
            .as_str()
            .unwrap()
            .starts_with("NOVA-0003\t")
    );
    assert_eq!(result["files"].as_object().unwrap().len(), 4);
    assert_eq!(result["preview"], json!(fixture.task_path("NOVA-0002")?));
    assert_eq!(result["opened"], json!(fixture.task_path("NOVA-0003")?));
    assert_eq!(
        result["folds"]["fold:NOVA-0001"]["rows"],
        json!([
            "NOVA-0001\t1\tNOVA-0001\tparse the input",
            "NOVA-0004\t1\t\x1b[2;3mNOVA-0004\x1b[22;23m\t\x1b[2;3mwrite the importer\x1b[22;23m",
        ])
    );
    Ok(())
}

#[test]
fn removed_mutations_and_reference_operations_are_not_exposed() -> anyhow::Result<()> {
    let fixture = Fixture::without_server()?;
    let result = fixture.run_lua(fixture.directory(), r#"
        vim.cmd("runtime plugin/pwf.lua")
        local client = require("pwf.client")
        local result = {}
        for _, operation in ipairs({ "create_task", "task_template", "update_task", "task_metadata", "list_tags", "task_action", "add_note", "list_projects" }) do
          result[operation] = await(function(done) client.request(operation, {}, done) end).err
        end
        local pwf = require("pwf")
        for _, method in ipairs({"new_task", "new_note", "actions", "complete", "insert_reference"}) do assert(pwf[method] == nil) end
        for _, mapping in ipairs({"new", "new-note", "actions", "done", "insert-reference"}) do
          assert(vim.fn.maparg("<Plug>(pwf-" .. mapping .. ")", "n") == "")
        end
        return result
    "#)?;
    for error in result.as_object().unwrap().values() {
        assert!(
            error.as_str().unwrap().contains("unknown operation"),
            "{error}"
        );
    }
    Ok(())
}

#[test]
fn unavailable_server_fails_without_blocking_the_caller() -> anyhow::Result<()> {
    let fixture = Fixture::without_server()?;
    let result = fixture.run_lua(
        fixture.directory(),
        r#"
        local order = {}
        local outcome = await(function(done)
          require("pwf.records").list({ status = "active", limit = 10 }, function(err, value)
            table.insert(order, "callback"); done(err, value)
          end)
          table.insert(order, "returned")
        end)
        return { order = order, err = outcome.err }
    "#,
    )?;
    assert_eq!(result["order"], json!(["returned", "callback"]));
    let error = result["err"].as_str().unwrap_or_default();
    assert!(
        error.starts_with("Cannot connect to pwf-server."),
        "{error}"
    );
    Ok(())
}

#[test]
fn child_rejects_a_different_plugin_protocol() -> anyhow::Result<()> {
    let output = Command::new(release_binary("pwf-nvim"))
        .args(["--protocol", "999"])
        .stdin(Stdio::null())
        .output()?;
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("serves plugin protocol 7, but the plugin requested 999"),
        "{stderr}"
    );
    Ok(())
}
