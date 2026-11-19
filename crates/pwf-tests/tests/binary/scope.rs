use crate::support::{ManagedProject, assert_success, project_id};

fn stdout(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
#[cfg(unix)]
fn scope_show_reports_the_active_mimux_profile_and_changes_point_at_mimux() {
    let fixture = ManagedProject::new(&project_id("FOO").unwrap(), "foo-bar").unwrap();
    let run = |arguments: &[&str]| fixture.database.command_args(arguments).output().unwrap();
    // A scope an earlier release kept in the client configuration is ignored.
    fixture
        .database
        .write_client_config("box_name = \"laptop\"\ndefault_project_scope = [\"FOO\"]\n")
        .unwrap();

    let shown = run(&["scope", "show", "--json"]);
    assert_success(&shown, "show an unset scope");
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&shown.stdout).unwrap(),
        serde_json::json!({ "profile": null, "projects": null })
    );
    fixture
        .database
        .set_default_scope(Some(("work", &["BET", "ALP"])))
        .unwrap();
    let shown = run(&["scope", "show", "--json"]);
    assert_success(&shown, "show the profile's scope");
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&shown.stdout).unwrap(),
        serde_json::json!({ "profile": "work", "projects": ["BET", "ALP"] })
    );
    assert_eq!(
        stdout(&run(&["scope", "show"])).trim(),
        "Default project scope, from the mimux profile work: BET, ALP"
    );

    for arguments in [&["scope", "set", "foo"][..], &["scope", "clear"][..]] {
        let refused = run(arguments);
        assert_eq!(refused.status.code(), Some(1), "{arguments:?}");
        let stderr = String::from_utf8_lossy(&refused.stderr);
        assert!(
            stderr.contains("mimux profile activate") && stderr.contains("mimux profile projects"),
            "{arguments:?}: {stderr}"
        );
    }
}

#[test]
#[cfg(unix)]
fn task_lists_default_to_the_scope_unless_a_project_or_all_is_requested() {
    let fixture = ManagedProject::new(&project_id("FOO").unwrap(), "foo-bar").unwrap();
    let root = tempfile::tempdir().unwrap();
    let other_tasks = root.path().join("other-tasks");
    std::fs::create_dir_all(&other_tasks).unwrap();
    fixture.database.add_directory_project(
        &project_id("BAR").unwrap(),
        "other",
        &root.path().join("other-source"),
        &other_tasks,
    );
    let run = |arguments: &[&str]| fixture.database.command_args(arguments).output().unwrap();
    for (project, title) in [("foo", "scoped task"), ("bar", "outside task")] {
        assert_success(&run(&["task", "add", project, title]), "add a task");
    }
    fixture
        .database
        .set_default_scope(Some(("work", &["FOO"])))
        .unwrap();

    for arguments in [&["task", "list"][..], &["list"][..]] {
        let listed = stdout(&run(arguments));
        assert!(listed.contains("FOO-0001"), "{arguments:?}: {listed}");
        assert!(!listed.contains("BAR-0001"), "{arguments:?}: {listed}");
    }
    for arguments in [
        &["task", "list", "--project", "bar"][..],
        &["bar"][..],
        &["task", "list", "--all"][..],
    ] {
        let listed = stdout(&run(arguments));
        assert!(listed.contains("BAR-0001"), "{arguments:?}: {listed}");
    }
    let everything = stdout(&run(&["task", "list", "--all"]));
    assert!(everything.contains("FOO-0001"), "{everything}");
}

#[test]
#[cfg(unix)]
fn task_lists_without_a_project_use_the_current_directory_before_the_scope() {
    let fixture = ManagedProject::new(&project_id("FOO").unwrap(), "foo-bar").unwrap();
    let root = tempfile::tempdir().unwrap();
    let checkout = root.path().join("bar");
    let checkout_nested = checkout.join("nested");
    let worktree_nested = root.path().join("bar.feat-login").join("nested");
    let outside = root.path().join("outside");
    let other_tasks = root.path().join("bar-tasks");
    for directory in [&checkout_nested, &worktree_nested, &outside, &other_tasks] {
        std::fs::create_dir_all(directory).unwrap();
    }
    fixture.database.add_directory_project(
        &project_id("BAR").unwrap(),
        "other",
        &checkout,
        &other_tasks,
    );
    let run = |directory: &std::path::Path, arguments: &[&str]| {
        fixture
            .database
            .command_args(arguments)
            .current_dir(directory)
            .output()
            .unwrap()
    };
    for (project, title) in [("foo", "scoped task"), ("bar", "folder task")] {
        assert_success(
            &run(&outside, &["task", "add", project, title]),
            "add a task",
        );
    }
    let lists = |directory: &std::path::Path, arguments: &[&str], expected: &[&str]| {
        let output = run(directory, arguments);
        assert_success(&output, "list tasks");
        let listed = stdout(&output);
        for id in ["FOO-0001", "BAR-0001"] {
            assert_eq!(
                listed.contains(id),
                expected.contains(&id),
                "{arguments:?} in {}: {listed}",
                directory.display()
            );
        }
    };

    lists(&outside, &["task", "list"], &["FOO-0001", "BAR-0001"]);
    fixture
        .database
        .set_default_scope(Some(("work", &["FOO"])))
        .unwrap();
    for arguments in [&["task", "list"][..], &["task", "ls"][..], &["list"][..]] {
        lists(&outside, arguments, &["FOO-0001"]);
        lists(&checkout_nested, arguments, &["BAR-0001"]);
        lists(&worktree_nested, arguments, &["BAR-0001"]);
    }
    lists(
        &checkout_nested,
        &["task", "list", "--project", "foo"],
        &["FOO-0001"],
    );
    lists(&checkout_nested, &["foo"], &["FOO-0001"]);
    lists(
        &checkout_nested,
        &["task", "list", "--all"],
        &["FOO-0001", "BAR-0001"],
    );

    assert_success(&run(&outside, &["project", "pause", "bar"]), "pause BAR");
    lists(&worktree_nested, &["task", "list"], &["BAR-0001"]);
}
