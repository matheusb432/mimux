#[cfg(unix)]
use crate::support::style::color_rgb;
use crate::support::{
    CommandTestExt, DatabaseFixture, ManagedProject, ProjectFixture, add_payload, assert_failure,
    project_id, run_server_with_database,
};

#[test]
fn project_mutations_confirm_the_result_and_preserve_json() {
    let root = tempfile::tempdir().unwrap();
    let fixture = DatabaseFixture::new(root.path().join("projects.sqlite3")).unwrap();
    let tasks = root.path().join("tasks");
    std::fs::create_dir_all(&tasks).unwrap();
    let payload = serde_json::json!({
        "id": "FOO", "title": "sample project",
        "tasks": { "kind": "directory", "path": tasks },
    })
    .to_string();
    assert_eq!(
        fixture
            .command_args(&["project", "add", "--kind", "directory", &payload])
            .success_stdout(),
        "Added project: FOO :: sample project\n"
    );
    for (verb, label, marker) in [
        ("pause", "Paused", " (paused)"),
        ("pause", "Already paused", " (paused)"),
        ("resume", "Resumed", ""),
        ("resume", "Already active", ""),
    ] {
        assert_eq!(
            fixture
                .command_args(&["project", verb, "FOO"])
                .success_stdout(),
            format!("{label} project: FOO :: sample project{marker}\n")
        );
    }
    let edited = fixture
        .command_args(&[
            "project",
            "edit",
            "FOO",
            "--snapshot-enabled",
            "true",
            "--json",
        ])
        .success_json();
    assert_eq!(
        edited,
        fixture
            .command_args(&["project", "get", "FOO"])
            .success_json()
    );
    let paused = fixture
        .command_args(&["project", "pause", "FOO", "--json"])
        .success_json();
    assert_eq!(paused["changed"], true);
    assert_eq!(paused["project"]["status"], "paused");
    assert_eq!(
        fixture
            .command_args(&["project", "pause", "FOO", "--json"])
            .success_json()["changed"],
        false
    );
    assert_eq!(
        fixture
            .command_args(&[
                "project",
                "rename",
                "FOO",
                "FOO",
                "--title",
                "renamed project",
                "--tasks",
                root.path().join("renamed-tasks").to_str().unwrap()
            ])
            .success_stdout(),
        "Renamed project: FOO :: renamed project (paused)\n"
    );
    assert_failure(
        fixture
            .command_args(&["project", "edit", "MISS", "--snapshot-enabled", "true"])
            .output()
            .unwrap(),
        &["MISS"],
    )
    .unwrap();
    let vault = root.path().join("vault");
    std::fs::create_dir_all(vault.join(".obsidian")).unwrap();
    assert_eq!(
        fixture
            .command_args(&[
                "project",
                "add-vault",
                "--id",
                "BAZ",
                "--tasks-path",
                "tasks/vault-project"
            ])
            .current_dir(vault)
            .success_stdout(),
        "Added project: BAZ :: vault-project\n"
    );
}

#[test]
#[cfg(unix)]
fn project_confirmations_color_only_identifiers_and_respect_no_color() {
    let fixture = ManagedProject::new(&project_id("PWF").unwrap(), "pwf").unwrap();
    fixture
        .database
        .write_user_config("[colors.project]\nactive = \"#010203\"\npaused = \"#040506\"\n")
        .unwrap();
    for (arguments, label, color, marker) in [
        (
            vec!["project", "edit", "PWF", "--snapshot-enabled", "true"],
            "Edited",
            color_rgb(1, 2, 3),
            "",
        ),
        (
            vec!["project", "pause", "PWF"],
            "Paused",
            color_rgb(4, 5, 6),
            " (paused)",
        ),
        (
            vec!["project", "edit", "PWF", "--snapshot-enabled", "false"],
            "Edited",
            color_rgb(4, 5, 6),
            " (paused)",
        ),
        (
            vec!["project", "resume", "PWF"],
            "Resumed",
            color_rgb(1, 2, 3),
            "",
        ),
    ] {
        assert_eq!(
            fixture
                .database
                .command_args(&arguments)
                .color()
                .success_stdout(),
            format!("{label} project: {color}PWF{color:#} :: pwf{marker}\n")
        );
    }
    assert_eq!(
        fixture
            .database
            .command_args(&["project", "edit", "PWF", "--snapshot-enabled", "true"])
            .color()
            .env("NO_COLOR", "1")
            .success_stdout(),
        "Edited project: PWF :: pwf\n"
    );
    let edited = fixture
        .database
        .command_args(&[
            "project",
            "edit",
            "PWF",
            "--snapshot-enabled",
            "false",
            "--json",
        ])
        .color()
        .success_json();
    assert_eq!(edited["snapshot_enabled"], false);
}

#[test]
fn project_list_defaults_to_rows_and_preserves_json_through_both_names() {
    let fixture = ManagedProject::new(&project_id("PWF").unwrap(), "pwf").unwrap();
    for name in ["list", "ls"] {
        let output = fixture
            .database
            .command_args(&["project", name])
            .success_stdout();
        assert_eq!(output, "PWF :: pwf\n");
        let json = fixture
            .database
            .command_args(&["project", name, "--json"])
            .success_json();
        assert_eq!(json[0]["id"], "PWF");
        assert_eq!(json[0]["title"], "pwf");
        assert_eq!(json[0]["status"], "active");
        assert_eq!(json[0]["snapshot_enabled"], false);
        assert!(json[0].get("tasks").is_some());
    }
}

#[test]
#[cfg(unix)]
fn project_list_colors_only_identifiers_by_project_state() {
    let fixture = ManagedProject::new(&project_id("PWF").unwrap(), "pwf").unwrap();
    let configured = "[colors.project]\nactive = \"#010203\"\npaused = \"#040506\"\n";
    for (config, state, color, marker) in [
        ("", "resume", color_rgb(100, 149, 237), ""),
        ("", "pause", color_rgb(255, 107, 138), " (paused)"),
        (configured, "resume", color_rgb(1, 2, 3), ""),
        (configured, "pause", color_rgb(4, 5, 6), " (paused)"),
    ] {
        fixture.database.write_user_config(config).unwrap();
        fixture
            .database
            .command_args(&["project", state, "PWF", "--json"])
            .success_json();
        let output = fixture
            .database
            .command_args(&["project", "list"])
            .color()
            .success_stdout();
        assert_eq!(output, format!("{color}PWF{color:#} :: pwf{marker}\n"));
        let json = fixture
            .database
            .command_args(&["project", "list", "--json"])
            .color()
            .success_json();
        assert_eq!(
            json[0]["status"],
            if state == "pause" { "paused" } else { "active" }
        );
    }
}

#[test]
fn project_removal_keeps_the_task_directory_and_names_what_it_dropped() {
    let root = tempfile::tempdir().unwrap();
    let fixture = DatabaseFixture::new(root.path().join("projects.sqlite3")).unwrap();
    let tasks = root.path().join("tasks");
    std::fs::create_dir_all(&tasks).unwrap();
    std::fs::write(tasks.join("FOO-0001.md"), "kept\n").unwrap();
    let payload = serde_json::json!({
        "id": "FOO", "title": "sample project",
        "tasks": { "kind": "directory", "path": tasks },
    })
    .to_string();
    fixture
        .command_args(&["project", "add", "--kind", "directory", &payload])
        .success_stdout();
    assert_failure(
        fixture
            .command_args(&["project", "remove", "FOO"])
            .output()
            .unwrap(),
        &["--yes"],
    )
    .unwrap();

    let removed = fixture
        .command_args(&["project", "remove", "FOO", "--yes"])
        .success_stdout();

    assert!(
        removed.starts_with(&format!(
            "Removed project: FOO :: sample project\nKept on disk:\n  task files and notes: {}\n\
             Dropped:\n",
            tasks.display()
        )),
        "{removed}"
    );
    assert_eq!(
        std::fs::read_to_string(tasks.join("FOO-0001.md")).unwrap(),
        "kept\n"
    );
    assert_eq!(
        fixture.command_args(&["project", "list"]).success_stdout(),
        ""
    );
    assert_failure(
        fixture
            .command_args(&["project", "remove", "FOO", "--yes"])
            .output()
            .unwrap(),
        &["FOO"],
    )
    .unwrap();
}

#[test]
fn application_project_errors_are_emitted_without_command_prefixes() {
    let fixture = ProjectFixture::new().unwrap();

    for operation in ["get", "pause", "resume"] {
        let output = fixture.run(&["project", operation, "xyz"]).unwrap();

        assert!(!output.status.success());
        assert_eq!(output.stdout, b"");
        let diagnostic = String::from_utf8(output.stderr).unwrap();
        assert!(
            diagnostic
                .starts_with("error: project not found: \"XYZ\"; no projects are registered\n"),
            "{diagnostic}"
        );
        assert!(
            diagnostic.contains(&format!("Usage: pwf project {operation}")),
            "{diagnostic}"
        );
        assert!(
            diagnostic.contains("For more information, try '--help'."),
            "{diagnostic}"
        );
    }
}

#[test]
fn server_database_open_failure_is_reported_only_as_a_diagnostic() {
    let directory = tempfile::tempdir().unwrap();

    assert_failure(
        run_server_with_database(directory.path()).unwrap(),
        &["project database", "unable to open database file"],
    )
    .unwrap();
}

#[test]
fn server_bootstraps_and_activates_a_fresh_database() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("projects.sqlite3");
    for _ in 0..2 {
        let fixture = DatabaseFixture::new(path.clone()).unwrap();
        assert_eq!(
            fixture.command_args(&["project", "list"]).success_stdout(),
            ""
        );
        assert_eq!(
            fixture
                .command_args(&["project", "ls", "--json"])
                .success_json(),
            serde_json::json!([])
        );
    }
    assert!(path.is_file());
}

#[test]
fn invalid_runtime_task_path_is_not_persisted() {
    let fixture = ProjectFixture::new().unwrap();
    let task_path = "~/tasks/../shared";
    let foo_project_id = project_id("foo").unwrap();
    let payload = add_payload(&foo_project_id, "foo", "/work/foo", task_path);

    assert_failure(
        fixture
            .run(&["project", "add", "--json", "--kind", "directory", &payload])
            .unwrap(),
        &["FOO", task_path],
    )
    .unwrap();
    assert_failure(fixture.run(&["project", "get", "FOO"]).unwrap(), &["FOO"]).unwrap();
}

#[test]
fn add_vault_uses_current_directory_and_source_less_projects_support_tasks() {
    let root = tempfile::tempdir().unwrap();
    let vault = root.path().join("vault");
    std::fs::create_dir_all(vault.join(".obsidian")).unwrap();
    let fixture = DatabaseFixture::new(root.path().join("pwf.sqlite3")).unwrap();
    let created = fixture
        .command_args(&[
            "project",
            "add-vault",
            "--json",
            "--id",
            "foo",
            "--tasks-path",
            "tasks/foo",
        ])
        .current_dir(&vault)
        .success_json();
    assert_eq!(created, serde_json::json!({"id": "FOO"}));
    let project = fixture
        .command_args(&["project", "get", "foo"])
        .success_json();
    assert_eq!(project["title"], "foo");
    assert_eq!(project["snapshot_enabled"], false);
    assert!(project["source"].is_null());
    fixture
        .command_args(&["task", "add", "foo", "sample /g verify a vault project"])
        .success_stdout();
    let listed = fixture
        .command_args(&["task", "list", "--project", "foo", "--long=rich"])
        .success_stdout();
    let listed_path = listed
        .lines()
        .find_map(|line| line.trim_start().strip_prefix("Path      "))
        .unwrap();
    assert_eq!(
        std::fs::canonicalize(listed_path).unwrap(),
        vault.join("tasks/foo/FOO-0001.md").canonicalize().unwrap()
    );
    assert!(listed.contains("## Goals\n\n- verify a vault project"));
    assert_failure(
        fixture
            .command_args(&["session", "foo1", "--dry-run"])
            .output()
            .unwrap(),
        &["has no source path", "pwf project edit FOO --source"],
    )
    .unwrap();
    fixture
        .command_args(&["project", "edit", "foo", "--source"])
        .arg(root.path())
        .success_stdout();
    let sourced = fixture
        .command_args(&["project", "get", "foo"])
        .success_json();
    assert_eq!(sourced["source"]["value"], root.path().to_str().unwrap());
    fixture
        .command_args(&["project", "edit", "foo", "--clear-source"])
        .success_stdout();
    let projects = fixture
        .command_args(&["project", "ls", "--json"])
        .success_json();
    assert_eq!(projects.as_array().unwrap().len(), 1);
    assert!(projects[0]["source"].is_null());
}

#[test]
fn project_add_json_defaults_snapshots_off_and_accepts_each_boolean_choice() {
    for enabled in [None, Some(false), Some(true)] {
        let fixture = ProjectFixture::new().unwrap();
        let root = tempfile::tempdir().unwrap();
        let mut payload = serde_json::json!({
            "id": "FOO",
            "title": "foo",
            "tasks": { "kind": "directory", "path": root.path().join("tasks") },
        });
        if let Some(enabled) = enabled {
            payload["snapshot_enabled"] = enabled.into();
        }
        let created = crate::support::success_json(
            fixture
                .run(&[
                    "project",
                    "add",
                    "--json",
                    "--kind",
                    "directory",
                    &payload.to_string(),
                ])
                .unwrap(),
        )
        .unwrap();
        assert_eq!(created["snapshot_enabled"], enabled.unwrap_or(false));
        let fetched =
            crate::support::success_json(fixture.run(&["project", "get", "FOO"]).unwrap()).unwrap();
        assert_eq!(fetched, created);
    }
}
