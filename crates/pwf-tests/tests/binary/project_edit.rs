use crate::support::{assert_failure, command};

#[test]
fn project_snapshot_edit_requires_a_boolean_and_preserves_omitted_values() {
    use crate::support::{CommandTestExt, ManagedProject, project_id};

    let fixture = ManagedProject::new(&project_id("FOO").unwrap(), "foo").unwrap();
    let before = fixture
        .database
        .command_args(&["project", "get", "FOO"])
        .success_json();
    assert_eq!(before["snapshot_enabled"], false);

    for arguments in [
        vec!["project", "edit", "FOO", "--snapshot-enabled"],
        vec!["project", "edit", "FOO", "--snapshot-enabled", "yes"],
    ] {
        let output = fixture.database.command_args(&arguments).output().unwrap();
        assert_eq!(output.status.code(), Some(2));
        assert_failure(output, &["--snapshot-enabled", "true", "false"]).unwrap();
    }
    assert_eq!(
        fixture
            .database
            .command_args(&["project", "get", "FOO"])
            .success_json(),
        before
    );

    for enabled in [true, false] {
        assert_eq!(
            fixture
                .database
                .command_args(&[
                    "project",
                    "edit",
                    "FOO",
                    "--snapshot-enabled",
                    if enabled { "true" } else { "false" },
                ])
                .success_stdout(),
            "Edited project: FOO :: foo\n"
        );
        let mut expected = before.clone();
        expected["snapshot_enabled"] = enabled.into();
        assert_eq!(
            fixture
                .database
                .command_args(&["project", "get", "FOO"])
                .success_json(),
            expected
        );

        fixture
            .database
            .command_args(&["project", "edit", "FOO", "--obsidian-vault", "~/notes"])
            .success_stdout();
        fixture
            .database
            .command_args(&["project", "edit", "FOO", "--clear-obsidian-vault"])
            .success_stdout();
        let listed = fixture
            .database
            .command_args(&["project", "list", "--json"])
            .success_json();
        assert_eq!(listed[0], expected);
    }
}

#[test]
fn project_edit_requires_at_least_one_update() {
    let output = command().args(["project", "edit", "foo"]).output().unwrap();

    assert_failure(output, &["--source <SOURCE>"]).unwrap();
}

#[test]
fn project_vault_json_and_independent_edit_clear_round_trip() {
    use assert_cmd::prelude::OutputAssertExt as _;

    use crate::support::{ManagedProject, project_id, success_json};
    let fixture = ManagedProject::new(&project_id("FOO").unwrap(), "foo").unwrap();
    let before = success_json(
        fixture
            .database
            .command()
            .args(["project", "get", "FOO"])
            .output()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(before.get("obsidian_vault"), Some(&serde_json::Value::Null));
    fixture
        .database
        .command()
        .args(["project", "edit", "FOO", "--obsidian-vault", "~/notes"])
        .assert()
        .success();
    let configured = success_json(
        fixture
            .database
            .command()
            .args(["project", "get", "FOO"])
            .output()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(configured["obsidian_vault"], "~/notes");
    assert_eq!(configured["source"], before["source"]);
    fixture
        .database
        .command()
        .args(["project", "edit", "FOO", "--clear-obsidian-vault"])
        .assert()
        .success();
    let cleared = success_json(
        fixture
            .database
            .command()
            .args(["project", "get", "FOO"])
            .output()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(cleared, before);
}

#[test]
fn task_directory_relocation_keeps_tasks_and_numbering_and_refuses_unsafe_destinations() {
    use crate::support::{CommandTestExt, ManagedProject, project_id};

    let fixture = ManagedProject::new(&project_id("FOO").unwrap(), "foo").unwrap();
    let run = |arguments: &[&str]| fixture.database.command_args(arguments).output().unwrap();
    fixture
        .database
        .command_args(&["task", "add", "foo", "moved task"])
        .success_stdout();
    let source = std::path::PathBuf::from(
        fixture
            .database
            .command_args(&["project", "get", "FOO"])
            .success_json()["tasks"]["path"]
            .as_str()
            .unwrap(),
    );
    let task_file = std::fs::read_dir(&source)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .find(|path| {
            std::fs::read_to_string(path).is_ok_and(|source| source.contains("id: FOO-0001"))
        })
        .unwrap();
    let task_bytes = std::fs::read(&task_file).unwrap();
    let root = tempfile::tempdir().unwrap();

    let occupied = root.path().join("occupied");
    std::fs::create_dir(&occupied).unwrap();
    std::fs::write(occupied.join("other.md"), "keep").unwrap();
    for destination in [occupied.clone(), source.join("archive")] {
        let refused = run(&[
            "project",
            "edit",
            "FOO",
            "--tasks",
            destination.to_str().unwrap(),
        ]);
        assert_eq!(refused.status.code(), Some(1), "{destination:?}");
        assert_eq!(std::fs::read(&task_file).unwrap(), task_bytes);
    }

    let destination = root.path().join("vault").join("games").join("foo");
    let moved = run(&[
        "project",
        "edit",
        "FOO",
        "--tasks",
        destination.to_str().unwrap(),
    ]);
    assert!(moved.status.success(), "{moved:?}");
    assert!(!source.exists());
    let relocated = destination.join(task_file.file_name().unwrap());
    assert_eq!(std::fs::read(relocated).unwrap(), task_bytes);
    assert_eq!(
        fixture
            .database
            .command_args(&["project", "get", "FOO"])
            .success_json()["tasks"]["path"],
        destination.to_str().unwrap()
    );
    let next = fixture
        .database
        .command_args(&["task", "add", "foo", "after the move"])
        .success_stdout();
    assert!(next.contains("FOO-0002"), "{next}");
}

#[test]
fn project_landing_edits_round_trip_through_project_get() {
    use crate::support::{CommandTestExt, ManagedProject, project_id};

    let fixture = ManagedProject::new(&project_id("FOO").unwrap(), "foo").unwrap();
    let landing = || {
        fixture
            .database
            .command_args(&["project", "get", "foo"])
            .success_json()["landing"]
            .clone()
    };
    assert_eq!(landing(), serde_json::json!({"mode": "off"}));

    for (arguments, expected) in [
        (
            vec!["--land-command", " just land "],
            serde_json::json!({"mode": "command", "command": "just land"}),
        ),
        (
            vec!["--land", "builtin"],
            serde_json::json!({"mode": "builtin"}),
        ),
        (vec!["--land", "off"], serde_json::json!({"mode": "off"})),
    ] {
        let mut command = vec!["project", "edit", "foo"];
        command.extend(arguments);
        assert_eq!(
            fixture.database.command_args(&command).success_stdout(),
            "Edited project: FOO :: foo\n"
        );
        assert_eq!(landing(), expected);
    }

    for (arguments, expected) in [
        (vec!["--land", "merge"], vec!["--land", "off", "builtin"]),
        (
            vec!["--land", "off", "--land-command", "just land"],
            vec!["--land", "--land-command"],
        ),
        (vec!["--land-command", " "], vec!["--land-command", "blank"]),
    ] {
        let mut command = vec!["project", "edit", "foo"];
        command.extend(arguments);
        let output = fixture.database.command_args(&command).output().unwrap();
        assert_eq!(output.status.code(), Some(2));
        assert_failure(output, &expected).unwrap();
    }
    assert_eq!(landing(), serde_json::json!({"mode": "off"}));
}
