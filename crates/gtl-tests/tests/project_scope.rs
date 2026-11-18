use anyhow::{Context as _, Result};
use assert_cmd::Command;
use predicates::str::contains;

use crate::common;

const EVERY_PROJECT: [&str; 3] = ["api", "docs", "web"];
const SCOPED_PROJECTS: [&str; 2] = ["api", "web"];

fn command(arguments: &[&str]) -> Command {
    let mut command = Command::new(common::cli_binary());
    command.args(arguments).env("NO_COLOR", "1");
    command
}

/// Lists the `Name` of each JSON result row, whatever the batch's exit status.
fn result_names(
    arguments: &[&str],
    rows: impl Fn(&serde_json::Value) -> &serde_json::Value,
) -> Result<Vec<String>> {
    let output = command(arguments).output()?;
    let json = serde_json::from_slice::<serde_json::Value>(&output.stdout)?;
    Ok(rows(&json)
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| row["Name"].as_str().map(str::to_owned))
        .collect())
}

fn json_stdout(arguments: &[&str]) -> Result<serde_json::Value> {
    let output = command(arguments)
        .assert()
        .success()
        .stderr("")
        .get_output()
        .stdout
        .clone();
    Ok(serde_json::from_slice(&output)?)
}

#[test]
fn project_scope_commands_manage_the_scope_that_batch_commands_cover() -> Result<()> {
    let _server = common::ServerHarness::start(None, None)?;
    let repositories = tempfile::tempdir()?;
    for (id, title) in [("API", "api"), ("DOCS", "docs"), ("WEB", "web")] {
        common::register_project(id, title, &repositories.path().join(title))?;
    }
    assert_eq!(
        result_names(&["project", "ls", "--json"], |json| json)?,
        EVERY_PROJECT
    );

    assert_push_without_a_scope_requires_all()?;
    set_and_show_the_scope()?;
    assert_batches_cover_the_scope_unless_asked_for_all()?;
    assert_invalid_arguments_leave_the_scope_unchanged()?;
    assert_an_invalid_scope_blocks_only_scoped_commands()?;
    clear_the_scope()?;
    assert_help_describes_the_scope();
    Ok(())
}

fn assert_push_without_a_scope_requires_all() -> Result<()> {
    for arguments in [
        &["project", "push", "--dry", "--json"][..],
        &["project", "push"],
    ] {
        command(arguments)
            .assert()
            .code(2)
            .stdout("")
            .stderr(contains("No default project scope is set."))
            .stderr(contains("Pass --all"));
    }
    assert_eq!(
        result_names(&["project", "push", "--all", "--dry", "--json"], |json| {
            &json["Selected"]
        })?,
        EVERY_PROJECT
    );
    Ok(())
}

fn set_and_show_the_scope() -> Result<()> {
    assert_eq!(
        json_stdout(&["project", "scope", "show", "--json"])?,
        serde_json::json!({"project_ids": null})
    );
    command(&["project", "scope", "show"])
        .assert()
        .success()
        .stdout("No default project scope\n")
        .stderr("");

    assert_eq!(
        json_stdout(&["project", "scope", "set", "web", "API", "WEB", "--json"])?,
        serde_json::json!({"project_ids": ["API", "WEB"]})
    );
    command(&["project", "scope", "show"])
        .assert()
        .success()
        .stdout("Default project scope: API, WEB\n")
        .stderr("");
    Ok(())
}

fn assert_batches_cover_the_scope_unless_asked_for_all() -> Result<()> {
    for (arguments, expected) in [
        (&["project", "ls", "--json"][..], &SCOPED_PROJECTS[..]),
        (&["ls", "--json"], &SCOPED_PROJECTS),
        (&["project", "ls", "--all", "--json"], &EVERY_PROJECT),
        (&["project", "pull", "--dry", "--json"], &SCOPED_PROJECTS),
        (
            &["project", "pull", "--all", "--dry", "--json"],
            &EVERY_PROJECT,
        ),
    ] {
        assert_eq!(
            result_names(arguments, |json| json)?,
            expected,
            "{arguments:?}"
        );
    }
    for (arguments, expected) in [
        (
            &["project", "push", "--dry", "--json"][..],
            &SCOPED_PROJECTS[..],
        ),
        (
            &["project", "push", "--all", "--dry", "--json"],
            &EVERY_PROJECT,
        ),
    ] {
        assert_eq!(
            result_names(arguments, |json| &json["Selected"])?,
            expected,
            "{arguments:?}"
        );
    }
    Ok(())
}

fn assert_invalid_arguments_leave_the_scope_unchanged() -> Result<()> {
    for (arguments, error) in [
        (&["project", "scope", "set"][..], "PROJECT_ID"),
        (
            &["project", "scope", "set", "API", "toolong"],
            "project ID must contain",
        ),
        (&["project", "scope", "show", "API"], "unexpected argument"),
    ] {
        command(arguments)
            .assert()
            .code(2)
            .stdout("")
            .stderr(contains(error));
    }
    assert_eq!(
        json_stdout(&["project", "scope", "show", "--json"])?,
        serde_json::json!({"project_ids": ["API", "WEB"]})
    );
    Ok(())
}

fn assert_an_invalid_scope_blocks_only_scoped_commands() -> Result<()> {
    let data_root = std::env::var_os("GIT_TOOLS_DATA_DIR").context("harness data directory")?;
    std::fs::write(
        std::path::Path::new(&data_root).join("project-scope.json"),
        "{}",
    )?;
    for arguments in [
        &["project", "ls"][..],
        &["project", "diff", "--raw"],
        &["project", "scope", "show"],
    ] {
        command(arguments)
            .assert()
            .code(3)
            .stdout("")
            .stderr(contains("The default project scope at"))
            .stderr(contains("is invalid"));
    }
    command(&["project", "ls", "--all", "--json"])
        .assert()
        .success()
        .stderr("");
    command(&["project", "diff", "--all", "--raw"])
        .assert()
        .success();
    Ok(())
}

fn clear_the_scope() -> Result<()> {
    assert_eq!(
        json_stdout(&["project", "scope", "clear", "--json"])?,
        serde_json::json!({"project_ids": null})
    );
    command(&["project", "scope", "clear"])
        .assert()
        .success()
        .stdout("No default project scope\n")
        .stderr("");
    assert_eq!(
        result_names(&["project", "ls", "--json"], |json| json)?,
        EVERY_PROJECT
    );
    Ok(())
}

fn assert_help_describes_the_scope() {
    command(&["project", "scope", "--help"])
        .assert()
        .success()
        .stderr("")
        .stdout(contains("Usage: git-tools project scope <COMMAND>"))
        .stdout(contains("`data export` omits it"));
    command(&["project", "scope", "set", "--help"])
        .assert()
        .success()
        .stderr("")
        .stdout(contains(
            "Usage: git-tools project scope set [OPTIONS] <PROJECT_ID>...",
        ));
    command(&["project", "push", "--help"])
        .assert()
        .success()
        .stderr("")
        .stdout(contains("ignoring the default project scope"))
        .stdout(contains("Without a default scope, pass --all"));
}
