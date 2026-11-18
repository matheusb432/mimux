use assert_cmd::prelude::OutputAssertExt as _;
use serde_json::{Value, json};

use crate::support::{CommandTestExt, ManagedProject, project_id, task_id, task_json};

const SHORTHAND: &str = "Ship JSON / keep it small /g one decoder /c the picker previews it";
const BODY: &str =
    "- keep it small\n\n# Goals\n\n- one decoder\n\n## Context\n\nthe picker previews it";
const METADATA: [&str; 7] = [
    "-p",
    "high",
    "-t",
    "cli",
    "--group",
    "release/docs",
    "--followup",
];

/// A project whose `alt` preset differs from the global one, so output proves which applied.
fn fixture() -> ManagedProject {
    let fixture = ManagedProject::new(&project_id("FOO").unwrap(), "foo-bar").unwrap();
    fixture
        .database
        .write_user_config("[task_body.projects]\nfoo = \"alt\"\n")
        .unwrap();
    fixture
}

fn add(fixture: &ManagedProject, arguments: &[&str]) -> Value {
    fixture
        .database
        .command_args(&[&["add", "foo", SHORTHAND][..], &METADATA, arguments].concat())
        .success_json()
}

fn listed_tasks(fixture: &ManagedProject) -> Value {
    fixture
        .database
        .command_args(&["task", "list", "--project", "foo", "--long=json"])
        .success_json()
}

fn without_created_groups(mut task: Value) -> Value {
    task.as_object_mut().unwrap().remove("created_groups");
    task
}

#[test]
fn json_add_prints_what_task_get_reports_and_replays_its_request_id() {
    let fixture = fixture();

    let added = add(&fixture, &["--json", "--request-id", "picker-1"]);
    assert_eq!(added["id"], "FOO-0001");
    assert_eq!(added["title"], "Ship JSON");
    assert_eq!(added["status"], "active");
    assert_eq!(added["body"], BODY);
    assert_eq!(added["priority"], "high");
    assert_eq!(added["tags"], json!(["cli"]));
    assert_eq!(added["group"], "release/docs");
    assert_eq!(added["followup"], true);
    assert_eq!(added["created_groups"], json!(["release", "release/docs"]));
    let got = task_json(&fixture.database, &task_id("FOO-0001").unwrap()).unwrap();
    assert_eq!(without_created_groups(added), got);

    let replayed = add(&fixture, &["--json", "--request-id", "picker-1"]);
    assert_eq!(replayed["created_groups"], json!([]));
    assert_eq!(without_created_groups(replayed), got);
    assert_eq!(listed_tasks(&fixture).as_array().unwrap().len(), 1);
}

#[test]
fn dry_run_previews_what_add_would_create_without_creating_it() {
    let fixture = fixture();

    let preview = add(&fixture, &["--dry-run", "--json"]);
    assert_eq!(listed_tasks(&fixture), json!([]));
    let mut added = add(&fixture, &["--json"]);
    assert_eq!(added["id"], "FOO-0001", "the dry run reserved no task ID");
    assert_eq!(
        added["created_groups"],
        json!(["release", "release/docs"]),
        "the dry run created no group"
    );
    added["id"] = Value::Null;
    added["created"] = Value::Null;
    assert_eq!(preview, without_created_groups(added));

    assert_eq!(
        fixture
            .database
            .command_args(&[
                "add",
                "foo",
                SHORTHAND,
                "--dry-run",
                "-p",
                "high",
                "-t",
                "cli"
            ])
            .success_stdout(),
        format!(
            "Would add task: Ship JSON\n  Project   FOO\n  Priority  high\n  Tags      cli\n\n{BODY}\n"
        )
    );
    let markdown = fixture
        .database
        .command_args(&[
            "task",
            "add",
            "foo",
            "Verbatim   title",
            "--body",
            "\n# Kept /g as written\n",
            "--dry-run",
            "--json",
        ])
        .assert()
        .success()
        .stderr("info: title whitespace normalized\n");
    let markdown: Value = serde_json::from_slice(&markdown.get_output().stdout).unwrap();
    assert_eq!(markdown["title"], "Verbatim title");
    assert_eq!(markdown["body"], "# Kept /g as written");
    assert_eq!(listed_tasks(&fixture).as_array().unwrap().len(), 1);
}

#[test]
fn json_and_dry_run_report_rejections_on_stderr_only() {
    let fixture = fixture();
    let modes = [&["--json"][..], &["--dry-run", "--json"], &["--dry-run"]];

    for mode in modes {
        let output = fixture
            .database
            .command_args(&[&["add", "fo", "task"][..], mode].concat())
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2), "{mode:?}: {output:?}");
        assert_eq!(output.stdout, b"", "{mode:?}");
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(stderr.contains("invalid value 'fo'"), "{mode:?}: {stderr}");
        assert!(stderr.contains("'foo'"), "{mode:?}: {stderr}");

        for (arguments, message) in [
            (
                &["/g", "goals", "without", "a", "title"][..],
                "nonempty title",
            ),
            (&[""], "Use shorthand"),
            (&[" ", "--body", "body"], "Task title cannot be empty"),
        ] {
            let output = fixture
                .database
                .command_args(&[&["add", "foo"][..], arguments, mode].concat())
                .output()
                .unwrap();
            assert_eq!(output.status.code(), Some(1), "{arguments:?} {mode:?}");
            assert_eq!(output.stdout, b"", "{arguments:?} {mode:?}");
            let stderr = String::from_utf8(output.stderr).unwrap();
            assert!(stderr.contains(message), "{arguments:?} {mode:?}: {stderr}");
        }
    }

    let output = fixture
        .database
        .command_args(&["add", "foo", "task", "--dry-run", "--request-id", "r-1"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(output.stdout, b"");
    assert!(
        String::from_utf8(output.stderr)
            .unwrap()
            .contains("--request-id")
    );
    assert_eq!(listed_tasks(&fixture), json!([]));
}
