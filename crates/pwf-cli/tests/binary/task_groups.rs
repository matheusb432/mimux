use assert_cmd::prelude::OutputAssertExt as _;

use crate::support::{CommandTestExt, ManagedProject, project_id, style::assert_plain};

fn fixture() -> ManagedProject {
    let fixture = ManagedProject::new(&project_id("FOO").unwrap(), "foo-bar").unwrap();
    for arguments in [
        ["task", "add", "foo", "Blocker"].as_slice(),
        ["task", "add", "foo", "Followup", "-b", "FOO-0001"].as_slice(),
    ] {
        fixture.database.command_args(arguments).success_stdout();
    }
    let added = fixture
        .database
        .command_args(&["task", "add", "foo", "Docs", "--group", "release_prep/docs"])
        .success_stdout();
    assert!(
        added.ends_with("\nCreated group: release_prep\nCreated group: release_prep/docs\n"),
        "{added:?}"
    );
    fixture
        .database
        .command_args(&[
            "task",
            "add",
            "foo",
            "Notes",
            "--group",
            "release_prep",
            "--independent",
        ])
        .success_stdout();
    fixture
}

#[test]
fn lists_fold_groups_and_blockers_unless_flat_or_long() {
    let fixture = fixture();
    let list = |arguments: &[&str]| {
        let output = fixture
            .database
            .command_args(&[&["list", "--project", "foo", "-o", "id:asc"][..], arguments].concat())
            .success_stdout();
        assert_plain(&output);
        output
    };

    assert_eq!(
        list(&[]),
        "⏵ FOO-0001  :: Blocker (+1 blocked)\n⏵ release_prep (2)  FOO-0003 :: Docs\n"
    );
    assert_eq!(
        list(&["--tree"]),
        "⏷ FOO-0001  :: Blocker\n\
         \x20   FOO-0002  :: Followup (blocked)\n\
         ⏷ release_prep (2)\n\
         \x20 ⏷ docs (1)\n\
         \x20     FOO-0003  :: Docs\n\
         \x20   FOO-0004  :: Notes\n"
    );
    assert_eq!(
        list(&["--flat"]),
        "FOO-0001  :: Blocker\nFOO-0002  :: Followup (blocked)\nFOO-0003  :: Docs\nFOO-0004  :: Notes\n"
    );
    assert_eq!(list(&["--group", "docs"]), "FOO-0003  :: Docs\n");
    assert_eq!(list(&["-n", "1"]).lines().count(), 2);

    let long = fixture
        .database
        .command_args(&["list", "--project", "foo", "-o", "id:asc", "--long=json"])
        .success_json();
    let grouping: Vec<(serde_json::Value, serde_json::Value)> = long
        .as_array()
        .unwrap()
        .iter()
        .map(|task| (task["group"].clone(), task["followup"].clone()))
        .collect();
    assert_eq!(
        grouping,
        [
            (serde_json::Value::Null, serde_json::Value::Null),
            (serde_json::Value::Null, serde_json::Value::Null),
            (
                serde_json::json!("release_prep/docs"),
                serde_json::Value::Null
            ),
            (serde_json::json!("release_prep"), serde_json::json!(false)),
        ]
    );

    let styled = fixture
        .database
        .command()
        .color()
        .args(["list", "--project", "foo", "--flat"])
        .output()
        .unwrap();
    let styled = String::from_utf8(styled.assert().success().get_output().stdout.clone()).unwrap();
    let followup = styled
        .lines()
        .find(|line| line.contains("Followup"))
        .unwrap();
    assert!(followup.contains("\x1b[2m"), "{followup:?}");
    assert!(!followup.contains("(blocked)"), "{followup:?}");

    fixture
        .database
        .command_args(&["list", "--group", "docs"])
        .assert()
        .failure()
        .code(2);
    fixture
        .database
        .command_args(&["list", "--long", "--tree"])
        .assert()
        .failure()
        .code(2);
}

#[test]
fn task_edits_and_group_commands_change_membership_and_the_group_tree() {
    let fixture = fixture();
    let run = |arguments: &[&str]| fixture.database.command_args(arguments).success_stdout();

    let record = run(&["task", "get", "FOO-0004", "--long=rich"]);
    assert!(record.contains("Group"), "{record}");
    assert!(record.contains("release_prep"), "{record}");
    assert!(record.contains("independent"), "{record}");

    assert_eq!(
        run(&["group", "list", "foo"]),
        "release_prep (1)\n  docs (1)\n"
    );
    run(&["task", "edit", "FOO-0004", "--no-group", "--followup"]);
    assert_eq!(
        run(&["group", "ls", "foo"]),
        "release_prep (0)\n  docs (1)\n"
    );
    assert_eq!(
        run(&[
            "group",
            "edit",
            "foo",
            "docs",
            "--name",
            "guides",
            "--no-parent"
        ]),
        "Edited group: guides\n"
    );
    fixture
        .database
        .command_args(&["group", "rm", "foo", "release_prep"])
        .assert()
        .failure()
        .code(1);
    assert_eq!(
        run(&["group", "rm", "foo", "release_prep", "--yes"]),
        "Removed group: release_prep\n"
    );
    assert_eq!(run(&["group", "ls", "foo"]), "guides (1)\n");
    let edited = run(&["task", "edit", "FOO-0002", "--group", "backend/api"]);
    assert!(
        edited.ends_with("\nCreated group: backend\nCreated group: backend/api\n"),
        "{edited:?}"
    );
    fixture
        .database
        .command_args(&["group", "edit", "foo", "guides"])
        .assert()
        .failure()
        .code(2);
}
