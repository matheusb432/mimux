use assert_cmd::prelude::OutputAssertExt as _;

use crate::support::{CommandTestExt, ManagedProject, project_id};

#[cfg(unix)]
#[test]
#[ignore = "calls paid OpenAI API using an isolated server and synthetic tasks"]
fn query_uses_live_decisions_through_the_cli_and_resident_server() {
    let key_file = std::env::var("PWF_OPENAI_API_KEY_FILE").unwrap();
    let fixture = ManagedProject::new(&project_id("SYN").unwrap(), "synthetic search").unwrap();
    for title in [
        "Resume interrupted coding-agent sessions",
        "Trust local HTTPS development certificates",
        "Remap terminal keyboard shortcuts",
    ] {
        fixture
            .database
            .command_args(&["add", "SYN", title])
            .success_stdout();
    }
    fixture
        .database
        .write_user_config(&format!(
            "[search]\nprovider = 'openai-decisions'\napi_key_file = '{key_file}'\n"
        ))
        .unwrap();
    for (query, expected) in [
        ("recover unfinished agent work", vec!["SYN-0001"]),
        (
            "trust development server TLS certificates",
            vec!["SYN-0002"],
        ),
        ("SYN-0002", vec!["SYN-0002"]),
        ("bake a lemon cake", Vec::new()),
        ("Infallible", Vec::new()),
        ("DropGuard", Vec::new()),
    ] {
        let started = std::time::Instant::now();
        let results = fixture
            .database
            .command_args(&["query", query, "-p", "SYN", "-n", "1", "--long=json"])
            .success_json();
        let ids: Vec<_> = results
            .as_array()
            .unwrap()
            .iter()
            .map(|task| task["id"].as_str().unwrap())
            .collect();
        eprintln!(
            "cli elapsed_ms={} query={query:?} result={ids:?}",
            started.elapsed().as_millis()
        );
        assert_eq!(ids, expected);
    }
}

#[test]
fn batch_task_commands_preserve_order_and_apply_shared_edits() {
    let fixture = ManagedProject::new(&project_id("FOO").unwrap(), "sample").unwrap();
    for title in ["first", "second", "third", "fourth"] {
        fixture
            .database
            .command_args(&["task", "add", "FOO", title])
            .success_stdout();
    }
    fixture
        .database
        .command_args(&[
            "task",
            "edit",
            "foo2,foo1",
            "--priority",
            "high",
            "--body",
            "shared body",
        ])
        .success_stdout();
    let tasks = fixture
        .database
        .command_args(&["task", "get", "foo2,foo1", "--long=json"])
        .success_json();
    assert_eq!(tasks[0]["id"], "FOO-0002");
    assert_eq!(tasks[1]["id"], "FOO-0001");
    assert!(
        tasks
            .as_array()
            .unwrap()
            .iter()
            .all(|task| task["priority"] == "high" && task["body"] == "shared body")
    );
    fixture
        .database
        .command_args(&["task", "done", "--id", "foo1,foo2", "-r", "finished"])
        .success_stdout();
    fixture
        .database
        .command_args(&["task", "cancel", "foo3,foo4", "-r", "superseded"])
        .success_stdout();
    let tasks = fixture
        .database
        .command_args(&["task", "get", "foo1,foo2,foo3,foo4", "--long=json"])
        .success_json();
    assert_eq!(tasks[0]["status"], "done");
    assert_eq!(tasks[1]["status"], "done");
    assert_eq!(tasks[2]["status"], "cancelled");
    assert_eq!(tasks[3]["status"], "cancelled");
    let rejected = fixture
        .database
        .command_args(&["activate", "foo1,foo2,foo3,foo4"])
        .assert()
        .failure()
        .code(1)
        .stdout("");
    assert!(String::from_utf8_lossy(&rejected.get_output().stderr).contains("--yes"));
    assert_eq!(
        fixture
            .database
            .command_args(&["get", "foo1,foo2,foo3,foo4", "--long=json"])
            .success_json(),
        tasks
    );
    fixture
        .database
        .command_args(&["activate", "foo1,foo2,foo3,foo4", "--yes"])
        .success_stdout();
    let tasks = fixture
        .database
        .command_args(&["get", "foo1,foo2,foo3,foo4", "--long=json"])
        .success_json();
    assert!(
        tasks
            .as_array()
            .unwrap()
            .iter()
            .all(|task| { task["status"] == "active" && task["completed_at"].is_null() })
    );
    fixture
        .database
        .command_args(&["task", "remove", "foo1,foo2,foo3,foo4", "--yes"])
        .success_stdout();
    assert_eq!(
        fixture
            .database
            .command_args(&["task", "list", "--all", "--long=json"])
            .success_json(),
        serde_json::json!([])
    );
}

#[test]
fn batch_backlog_and_activate_preserve_order_and_update_every_task() {
    let fixture = ManagedProject::new(&project_id("FOO").unwrap(), "sample").unwrap();
    for title in ["first", "second", "third", "fourth"] {
        fixture
            .database
            .command_args(&["task", "add", "FOO", title])
            .success_stdout();
    }
    for (arguments, status) in [
        (vec!["backlog", "foo2,foo4,foo3,foo1"], "backlog"),
        (
            vec!["task", "activate", "--id", "foo2,foo4,foo3,foo1"],
            "active",
        ),
    ] {
        let output = fixture.database.command_args(&arguments).success_stdout();
        assert_eq!(output.lines().count(), 4);
        for (line, id) in output
            .lines()
            .zip(["FOO-0002", "FOO-0004", "FOO-0003", "FOO-0001"])
        {
            assert!(line.contains(id), "{output}");
        }
        let tasks = fixture
            .database
            .command_args(&["get", "foo1,foo2,foo3,foo4", "--long=json"])
            .success_json();
        assert!(
            tasks
                .as_array()
                .unwrap()
                .iter()
                .all(|task| task["status"] == status)
        );
    }
}

#[test]
fn batch_clone_preserves_source_order_and_applies_the_destination_to_each_task() {
    let fixture = ManagedProject::new(&project_id("FOO").unwrap(), "sample").unwrap();
    let destination = tempfile::tempdir().unwrap();
    let tasks_path = destination.path().join("tasks");
    std::fs::create_dir(&tasks_path).unwrap();
    fixture.database.add_directory_project(
        &project_id("BAR").unwrap(),
        "destination",
        destination.path(),
        &tasks_path,
    );
    for title in ["first", "second"] {
        fixture
            .database
            .command_args(&["add", "FOO", title, "--body", title])
            .success_stdout();
    }
    let originals = fixture
        .database
        .command_args(&["get", "foo2,foo1", "--long=json"])
        .success_json();
    let rejected = fixture
        .database
        .command_args(&["clone", "foo2,foo1", "--request-id", "retry"])
        .assert()
        .failure()
        .code(1)
        .stdout("");
    assert!(
        String::from_utf8_lossy(&rejected.get_output().stderr)
            .contains("--request-id requires a single task ID")
    );
    let tasks = fixture
        .database
        .command_args(&["list", "--all", "--long=json"])
        .success_json();
    assert_eq!(tasks.as_array().unwrap().len(), 2);

    for (arguments, ids) in [
        (vec!["clone", "foo2,foo1"], "foo3,foo4"),
        (
            vec!["task", "clone", "--id", "foo2,foo1", "--project", "BAR"],
            "bar1,bar2",
        ),
    ] {
        let output = fixture.database.command_args(&arguments).success_stdout();
        let clones = fixture
            .database
            .command_args(&["get", ids, "--long=json"])
            .success_json();
        assert_eq!(output.lines().count(), 2);
        for ((cloned, original), line) in clones
            .as_array()
            .unwrap()
            .iter()
            .zip(originals.as_array().unwrap())
            .zip(output.lines())
        {
            assert!(line.contains(cloned["id"].as_str().unwrap()), "{output}");
            assert_eq!(cloned["title"], original["title"]);
            assert_eq!(cloned["body"], original["body"]);
            assert_eq!(cloned["status"], "active");
        }
    }
    assert_eq!(
        fixture
            .database
            .command_args(&["get", "foo2,foo1", "--long=json"])
            .success_json(),
        originals
    );
}

#[test]
fn query_searches_bodies_and_projects_and_projects_only_selected_header_fields() {
    let fixture = ManagedProject::new(&project_id("FOO").unwrap(), "sample").unwrap();
    fixture
        .database
        .command_args(&[
            "task",
            "add",
            "FOO",
            "Parser cleanup",
            "--body",
            "Handle Unicode café tokens.",
            "--effort",
            "high",
        ])
        .success_stdout();
    fixture
        .database
        .write_user_config("task_header_fields = [\"title\", \"effort\"]\n")
        .unwrap();
    let output = fixture
        .database
        .command_args(&["task", "get", "foo1", "--long=rich"])
        .success_stdout();
    assert!(
        output.starts_with("FOO-0001 :: Parser cleanup\n  Effort  high\n\n"),
        "{output}"
    );
    assert!(!output.contains("Path"));
    assert!(!output.contains("Priority"));
    let found = fixture
        .database
        .command_args(&["task", "query", "cafe", "-p", "FOO", "--long=json"])
        .success_json();
    assert_eq!(found[0]["id"], "FOO-0001");
    let fuzzy = fixture
        .database
        .command_args(&[
            "task",
            "query",
            "parser cleaup",
            "--project",
            "FOO",
            "--long=rich",
        ])
        .color()
        .success_stdout();
    assert!(fuzzy.contains("\x1b["), "{fuzzy}");
    assert!(!fuzzy.contains("Path"));
    fixture
        .database
        .write_user_config("task_header_fields = []\n")
        .unwrap();
    let output = fixture
        .database
        .command_args(&["task", "get", "foo1", "--long=rich"])
        .success_stdout();
    assert!(output.starts_with("FOO-0001\n\nHandle Unicode"), "{output}");
    assert!(!output.contains("Parser cleanup"));
    let raw = fixture
        .database
        .command_args(&["task", "get", "foo1"])
        .success_stdout();
    assert!(raw.contains("title: \"Parser cleanup\""));
    assert!(raw.contains("effort: high"));
}

#[test]
fn batch_rejects_invalid_lists_before_writes_and_reports_partial_progress() {
    let fixture = ManagedProject::new(&project_id("FOO").unwrap(), "sample").unwrap();
    for title in ["first", "second"] {
        fixture
            .database
            .command_args(&["task", "add", "FOO", title])
            .success_stdout();
    }
    for operation in ["done", "backlog", "activate", "clone"] {
        for ids in ["foo1,", "foo1,FOO-0001", "foo1,invalid"] {
            fixture
                .database
                .command_args(&[operation, ids])
                .assert()
                .failure()
                .code(2)
                .stdout("");
        }
    }
    let result = fixture
        .database
        .command_args(&[
            "task",
            "edit",
            "foo1,foo2",
            "--append-body",
            "extra",
            "--request-id",
            "retry",
        ])
        .output()
        .unwrap();
    assert!(!result.status.success());
    let tasks = fixture
        .database
        .command_args(&["task", "get", "foo1,foo2", "--long=json"])
        .success_json();
    assert!(tasks.as_array().unwrap().iter().all(
        |task| task["status"] == "active" && !task["body"].as_str().unwrap().contains("extra")
    ));
    let result = fixture
        .database
        .command_args(&["backlog", "foo1,foo9999,foo2"])
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stdout).contains("FOO-0001"));
    assert!(String::from_utf8_lossy(&result.stderr).contains("1 earlier task(s) completed"));
    let tasks = fixture
        .database
        .command_args(&["task", "get", "foo1,foo2", "--long=json"])
        .success_json();
    assert_eq!(tasks[0]["status"], "backlog");
    assert_eq!(tasks[1]["status"], "active");
    let paths = fixture
        .database
        .command_args(&["task", "get", "foo2,foo1", "--path"])
        .success_stdout();
    assert!(paths.lines().next().unwrap().ends_with("FOO-0002.md"));
    assert_eq!(paths.lines().count(), 2);
}

#[test]
fn query_scope_prefers_explicit_project_then_deepest_directory_then_every_project() {
    use crate::support::DatabaseFixture;
    let root = tempfile::tempdir().unwrap();
    let database = DatabaseFixture::new(root.path().join("projects.sqlite3")).unwrap();
    let source = root.path().join("source");
    let nested = source.join("nested");
    for (id, path) in [
        ("FOO", source.clone()),
        ("BAR", nested.clone()),
        ("BAZ", root.path().join("paused")),
    ] {
        let tasks = root.path().join(format!("tasks-{id}"));
        std::fs::create_dir_all(&path).unwrap();
        std::fs::create_dir_all(&tasks).unwrap();
        database.add_directory_project(&project_id(id).unwrap(), id, &path, &tasks);
        database
            .command_args(&[
                "task",
                "add",
                id,
                "Needle task",
                "--body",
                "searchable contents",
            ])
            .success_stdout();
    }
    database
        .command_args(&["task", "edit", "FOO-0001,BAR-0001", "--priority", "highest"])
        .success_stdout();
    let changed = database
        .command_args(&["task", "get", "FOO-0001,BAR-0001", "--long=json"])
        .success_json();
    assert!(
        changed
            .as_array()
            .unwrap()
            .iter()
            .all(|task| task["priority"] == "highest")
    );
    database
        .command_args(&["task", "done", "BAZ-0001"])
        .success_stdout();
    database
        .command_args(&["project", "pause", "BAZ"])
        .success_stdout();
    database
        .set_default_scope(Some(("work", &["FOO"])))
        .unwrap();
    let query = ["task", "query", "needle", "--long=json"];
    let found = database
        .command_args(&query)
        .current_dir(&nested)
        .success_json();
    assert_eq!(found.as_array().unwrap().len(), 1);
    assert_eq!(found[0]["id"], "BAR-0001");
    let found = database
        .command_args(&query)
        .args(["-p", "FOO"])
        .current_dir(&nested)
        .success_json();
    assert_eq!(found[0]["id"], "FOO-0001");
    let found = database
        .command_args(&query)
        .current_dir(root.path())
        .success_json();
    assert_eq!(found.as_array().unwrap().len(), 3);
    let found = database
        .command_args(&query)
        .args(["--project", "BAZ"])
        .current_dir(&source)
        .success_json();
    assert_eq!(found[0]["id"], "BAZ-0001");
    let found = database
        .command_args(&["task", "query", "zzzzzz", "--long=json"])
        .current_dir(root.path())
        .success_json();
    assert_eq!(found, serde_json::json!([]));
    database
        .command_args(&["task", "query", "   "])
        .assert()
        .failure()
        .stdout("");
}

#[test]
fn query_searches_beyond_the_first_page_and_list_cap() {
    let mut fixture = ManagedProject::new(&project_id("FOO").unwrap(), "sample").unwrap();
    fixture
        .database
        .command_args(&["task", "add", "FOO", "placeholder"])
        .success_stdout();
    let path = fixture
        .database
        .command_args(&["task", "get", "foo1", "--path"])
        .success_stdout();
    let directory = std::path::Path::new(path.trim()).parent().unwrap();
    for number in 1..=405 {
        std::fs::write(directory.join(format!("FOO-{number:04}.md")), format!("---\nid: FOO-{number:04}\ntitle: sample {number}\nstatus: active\n---\n\nSearch this unique phrase.\n")).unwrap();
    }
    std::fs::write(directory.join("FOO-0001.md"), "---\nid: FOO-0001\ntitle: unique rank winner\nstatus: active\n---\n\nSearch this unique phrase.\n").unwrap();
    let found = fixture
        .database
        .command_args(&["task", "query", "unique", "-p", "FOO", "--long=json"])
        .success_json();
    assert_eq!(found.as_array().unwrap().len(), 5);
    assert_eq!(found[0]["id"], "FOO-0001");
    assert_eq!(found[1]["id"], "FOO-0405");
    let found = fixture
        .database
        .command_args(&[
            "task",
            "query",
            "unique",
            "-p",
            "FOO",
            "--long=json",
            "-n",
            "405",
        ])
        .success_json();
    assert_eq!(found.as_array().unwrap().len(), 405);
    assert_eq!(found[404]["id"], "FOO-0002");

    #[cfg(unix)]
    {
        fixture
            .database
            .write_user_config("[search]\nmodel = \"test-model\"\n")
            .unwrap();
        let stub = tempfile::tempdir().unwrap();
        let path = install_ranker(stub.path());
        let log = stub.path().join("ranker.log");
        fixture
            .database
            .restart_server_with_env(&[("PATH", &path), ("RANKER_STUB_LOG", log.to_str().unwrap())])
            .unwrap();
        std::fs::write(
            log.with_extension("log.answer"),
            "FOO-0007 FOO-0001 FOO-0006",
        )
        .unwrap();
        let query = ["task", "query", "unique", "-p", "FOO", "--long=json"];
        let ranked = fixture.database.command_args(&query).success_stdout();
        assert_eq!(query_ids(&ranked), ["FOO-0001", "FOO-0007"]);
        let offered = std::fs::read_to_string(&log).unwrap();
        assert!(offered.contains("FOO-0001 unique rank winner\n"));
        assert!(offered.contains("FOO-0007 sample 7\n"));
        assert!(!offered.contains("FOO-0006 sample 6\n"));
        std::fs::remove_file(log.with_extension("log.answer")).unwrap();
        let fallback = fixture.database.command_args(&query).success_stdout();
        assert_eq!(
            query_ids(&fallback),
            ["FOO-0001", "FOO-0405", "FOO-0404", "FOO-0403", "FOO-0402"]
        );
    }
}

#[test]
fn query_limit_defaults_and_overrides_keep_the_most_relevant_tasks() {
    let fixture = ManagedProject::new(&project_id("FOO").unwrap(), "sample").unwrap();
    for number in 1..=8 {
        let title = if number == 1 {
            "needle title winner".into()
        } else {
            format!("Body only result {number}")
        };
        fixture
            .database
            .command_args(&[
                "task",
                "add",
                "FOO",
                &title,
                "--body",
                "A needle in the body",
            ])
            .success_stdout();
    }
    let query = ["task", "query", "needle", "-p", "FOO", "--long=json"];
    let found = fixture.database.command_args(&query).success_json();
    assert_eq!(found.as_array().unwrap().len(), 5);
    assert_eq!(found[0]["id"], "FOO-0001");
    fixture
        .database
        .write_user_config("default_query_limit = 3\n")
        .unwrap();
    assert_eq!(
        fixture
            .database
            .command_args(&query)
            .success_json()
            .as_array()
            .unwrap()
            .len(),
        3
    );
    for option in ["-n", "--number"] {
        let found = fixture
            .database
            .command_args(&query)
            .args([option, "7"])
            .success_json();
        assert_eq!(found.as_array().unwrap().len(), 7);
        assert_eq!(found[0]["id"], "FOO-0001");
    }
    for value in ["0", "100001", "invalid"] {
        fixture
            .database
            .command_args(&query)
            .args(["-n", value])
            .assert()
            .failure();
    }
}

#[cfg(target_os = "linux")]
fn terminal_output(command: std::process::Command) -> String {
    use expectrl::Expect as _;
    let mut session = expectrl::Session::spawn(command).unwrap();
    session.set_expect_timeout(Some(std::time::Duration::from_secs(10)));
    let capture = session.expect(expectrl::Eof).unwrap();
    String::from_utf8_lossy(capture.get(0).unwrap()).replace("\r\n", "\n")
}

#[cfg(target_os = "linux")]
#[test]
fn query_terminal_defaults_to_titles_for_body_matches_even_without_color() {
    let fixture = ManagedProject::new(&project_id("FOO").unwrap(), "sample").unwrap();
    for title in ["Parser", "Catalog"] {
        fixture
            .database
            .command_args(&[
                "task",
                "add",
                "FOO",
                title,
                "--body",
                "Search café tokens.",
                "--effort",
                "high",
            ])
            .success_stdout();
    }
    fixture
        .database
        .write_user_config("task_header_fields = []\n")
        .unwrap();
    let query = ["task", "query", "cafe", "--on:body", "-p", "FOO"];
    for no_color in [false, true] {
        let mut command = fixture.database.command_args(&query);
        if no_color {
            command.env("NO_COLOR", "1");
        } else {
            command.color();
        }
        let output = terminal_output(command);
        let plain = dialoguer::console::strip_ansi_codes(&output);
        assert_eq!(plain, "FOO-0002 :: Catalog\nFOO-0001 :: Parser\n");
        assert_eq!(output.contains('\x1b'), !no_color);
    }
    let mut command =
        fixture
            .database
            .command_args(&["task", "query", "parser", "--on:title", "-p", "FOO"]);
    command.color();
    assert!(terminal_output(command).contains("\x1b[1;7mParser\x1b[22;27m"));
    let raw = fixture.database.command_args(&query).success_stdout();
    assert!(raw.contains("Search café tokens."));
    assert!(raw.contains("effort: high"));
}

#[cfg(target_os = "linux")]
fn body_line_fixture() -> ManagedProject {
    let fixture = ManagedProject::new(&project_id("FOO").unwrap(), "sample").unwrap();
    let body = (1..=20)
        .map(|line| format!("body-line-{line:02} needle"))
        .collect::<Vec<_>>()
        .join("\n");
    fixture
        .database
        .command_args(&["task", "add", "FOO", "Parser", "--body", &body])
        .success_stdout();
    fixture
}

#[cfg(target_os = "linux")]
#[test]
fn interactive_get_and_long_query_apply_body_line_defaults_and_overrides() {
    let fixture = body_line_fixture();
    let get = vec!["task", "get", "foo1"];
    let query = vec!["task", "query", "needle", "-p", "FOO", "--long"];
    fixture
        .database
        .write_user_config("task_header_fields = ['title']\n")
        .unwrap();
    for args in [&get, &query] {
        let output = terminal_output(fixture.database.command_args(args));
        assert!(output.contains("body-line-20 needle"), "{output}");
        assert!(!output.contains("body lines omitted"));
    }
    fixture
        .database
        .write_user_config("task_header_fields = ['title']\ntask_body_lines_max = 5\n")
        .unwrap();
    for args in [&get, &query] {
        for (limit, last, omitted) in [
            (None, "05", 15),
            (Some("2"), "02", 18),
            (Some("0"), "20", 0),
        ] {
            let mut command = fixture.database.command_args(args);
            command.env("NO_COLOR", "1");
            if let Some(limit) = limit {
                command.args(["--body-lines", limit]);
            }
            let output = terminal_output(command);
            assert!(!output.contains('\x1b'));
            assert!(
                output.contains(&format!("body-line-{last} needle")),
                "{output}"
            );
            assert_eq!(
                output.contains("body-line-20 needle"),
                omitted == 0,
                "{output}"
            );
            assert_eq!(
                output.contains("body lines omitted"),
                omitted > 0,
                "{output}"
            );
            if omitted > 0 {
                assert!(
                    output.contains(&format!("… {omitted} body lines omitted")),
                    "{output}"
                );
            }
        }
    }
    fixture
        .database
        .command_args(&["task", "get", "foo1", "--path", "--body-lines", "2"])
        .assert()
        .failure();
    fixture
        .database
        .command_args(&["task", "get", "foo1", "--body-lines", "-1"])
        .assert()
        .failure();
    fixture
        .database
        .command_args(&["task", "query", "needle", "--body-lines", "2"])
        .assert()
        .failure();
}

#[cfg(target_os = "linux")]
#[test]
fn body_exports_remain_complete_when_line_limits_are_requested() {
    let fixture = body_line_fixture();
    fixture
        .database
        .write_user_config("task_body_lines_max = 5\n")
        .unwrap();
    for args in [
        vec!["task", "get", "foo1"],
        vec!["task", "query", "needle", "-p", "FOO"],
    ] {
        for format in ["rich", "md", "json"] {
            let flag = format!("--long={format}");
            let mut command = fixture.database.command_args(&args);
            command.args([&flag, "--body-lines", "2"]);
            let output = command.success_stdout();
            assert!(output.contains("body-line-20 needle"), "{output}");
            assert!(!output.contains("body lines omitted"));
            if format != "rich" {
                let mut command = fixture.database.command_args(&args);
                command.args([&flag, "--body-lines", "2"]);
                let output = terminal_output(command);
                assert!(output.contains("body-line-20 needle"), "{output}");
                assert!(!output.contains("body lines omitted"));
            }
        }
    }
}

#[test]
#[cfg(target_os = "linux")]
fn query_terminal_highlights_unicode_matches_and_keeps_raw_output_plain() {
    let fixture = ManagedProject::new(&project_id("FOO").unwrap(), "sample").unwrap();
    fixture
        .database
        .command_args(&[
            "task",
            "add",
            "FOO",
            "Parser",
            "--body",
            "Search café tokens.",
            "--effort",
            "high",
        ])
        .success_stdout();
    fixture
        .database
        .write_user_config("task_header_fields = [\"title\", \"effort\"]\n")
        .unwrap();
    let mut command = fixture
        .database
        .command_args(&["task", "query", "cafe", "-p", "FOO", "--long"]);
    command.color();
    let output = terminal_output(command);
    assert!(output.contains("\x1b[1;7mcafé\x1b[22;27m"), "{output:?}");
    let plain = dialoguer::console::strip_ansi_codes(&output);
    assert!(
        plain.starts_with("FOO-0001 :: Parser\n  Effort  high\n\n"),
        "{plain}"
    );
    let get = fixture
        .database
        .command_args(&["task", "get", "foo1"])
        .success_stdout();
    let query = fixture
        .database
        .command_args(&["task", "query", "cafe", "-p", "FOO"])
        .color()
        .success_stdout();
    assert_eq!(query, get);
    let plain = fixture
        .database
        .command_args(&["task", "query", "cafe", "-p", "FOO", "--long=rich"])
        .success_stdout();
    assert!(!plain.contains('\x1b'));
}

#[test]
fn query_requires_local_matches_and_can_select_title_or_body() {
    let fixture = ManagedProject::new(&project_id("FOO").unwrap(), "sample").unwrap();
    for (title, body) in [
        ("Session launcher", "Start the worker."),
        ("Task editor", "Document session behavior."),
        ("File cleanup", "s e s s i o n"),
        ("Sessoin recovery", "Recover the worker."),
        ("Section styling", "Render headings."),
        ("sess", "ion"),
    ] {
        fixture
            .database
            .command_args(&["task", "add", "FOO", title, "--body", body])
            .success_stdout();
    }
    for (extra, expected) in [
        (vec![], vec!["FOO-0001", "FOO-0002", "FOO-0004"]),
        (vec!["--on:title"], vec!["FOO-0001", "FOO-0004"]),
        (vec!["--on:body"], vec!["FOO-0002"]),
    ] {
        let found = fixture
            .database
            .command_args(&["task", "query", "session", "-p", "FOO", "--long=json"])
            .args(extra)
            .success_json();
        let mut ids: Vec<_> = found
            .as_array()
            .unwrap()
            .iter()
            .map(|task| task["id"].as_str().unwrap())
            .collect();
        assert_eq!(
            found.as_array().unwrap().last().unwrap()["id"],
            *expected.last().unwrap()
        );
        ids.sort_unstable();
        assert_eq!(ids, expected);
    }
    let found = fixture
        .database
        .command_args(&[
            "task",
            "query",
            "session launcher",
            "-p",
            "FOO",
            "--long=json",
        ])
        .success_json();
    assert_eq!(found.as_array().unwrap().len(), 1);
    assert_eq!(found[0]["id"], "FOO-0001");
    for field in ["--on:title", "--on:body"] {
        let found = fixture
            .database
            .command_args(&["task", "query", "foo", field, "-p", "FOO", "--long=json"])
            .success_json();
        assert_eq!(found, serde_json::json!([]));
    }
    fixture
        .database
        .command_args(&["task", "query", "session", "--on:title", "--on:body"])
        .assert()
        .failure()
        .code(2)
        .stdout("");
}

#[test]
fn query_highlights_only_the_selected_field() {
    let fixture = ManagedProject::new(&project_id("FOO").unwrap(), "sample").unwrap();
    fixture
        .database
        .command_args(&["task", "add", "FOO", "session", "--body", "session"])
        .success_stdout();
    fixture
        .database
        .write_user_config("task_header_fields = [\"title\"]\n")
        .unwrap();
    for field in ["--on:title", "--on:body"] {
        let output = fixture
            .database
            .command_args(&[
                "task",
                "query",
                "session",
                field,
                "-p",
                "FOO",
                "--long=rich",
            ])
            .color()
            .success_stdout();
        let (heading, body) = output.split_once("\n\n").unwrap();
        assert_eq!(output.matches("\x1b[1;7msession\x1b[22;27m").count(), 1);
        assert_eq!(heading.contains("\x1b[1;7msession"), field == "--on:title");
        assert_eq!(body.contains("\x1b[1;7msession"), field == "--on:body");
    }
}

#[cfg(unix)]
fn install_ranker(directory: &std::path::Path) -> String {
    use std::os::unix::fs::PermissionsExt as _;

    let bin = directory.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::copy(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/claude-ranker-stub.sh"),
        bin.join("claude"),
    )
    .unwrap();
    std::fs::set_permissions(bin.join("claude"), std::fs::Permissions::from_mode(0o755)).unwrap();
    format!(
        "{}:{}",
        bin.display(),
        std::env::var("PATH").unwrap_or_default()
    )
}

#[cfg(unix)]
fn query_ids(output: &str) -> Vec<String> {
    serde_json::from_str::<serde_json::Value>(output)
        .unwrap()
        .as_array()
        .unwrap()
        .iter()
        .map(|task| task["id"].as_str().unwrap().to_string())
        .collect()
}

#[cfg(unix)]
#[test]
fn query_ranks_title_matches_then_newer_tasks_and_lets_a_configured_model_choose() {
    let mut fixture = ManagedProject::new(&project_id("FOO").unwrap(), "sample").unwrap();
    for (title, body) in [
        ("Add update verb", "Mentions a session in passing."),
        ("Session dispatch", ""),
        ("Session warnings", ""),
        ("Agent launches", "Starts coding agents."),
    ] {
        fixture
            .database
            .command_args(&["task", "add", "FOO", title, "--body", body])
            .success_stdout();
    }
    let query = ["task", "query", "session", "-p", "FOO", "--long=json"];
    assert_eq!(
        query_ids(&fixture.database.command_args(&query).success_stdout()),
        ["FOO-0003", "FOO-0002", "FOO-0001"]
    );

    fixture
        .database
        .write_user_config("[search]\nmodel = \"test-model\"\n")
        .unwrap();
    let directory = tempfile::tempdir().unwrap();
    let path = install_ranker(directory.path());
    let log = directory.path().join("ranker.log");
    fixture
        .database
        .restart_server_with_env(&[("PATH", &path), ("RANKER_STUB_LOG", log.to_str().unwrap())])
        .unwrap();
    std::fs::write(
        log.with_extension("log.answer"),
        "FOO-0004\nFOO-0002\nFOO-9999",
    )
    .unwrap();
    let ranked = fixture.database.command_args(&query).success_stdout();
    assert_eq!(query_ids(&ranked), ["FOO-0002", "FOO-0003", "FOO-0004"]);
    let request = std::fs::read_to_string(&log).unwrap();
    assert!(
        request.starts_with("Query: session\nLimit: 4\nFOO-0003 Session warnings\n"),
        "{request}"
    );
    assert!(request.contains("FOO-0004 Agent launches\n"), "{request}");
    assert!(request.contains("-p --model test-model"), "{request}");

    std::fs::remove_file(log.with_extension("log.answer")).unwrap();
    let fallback = fixture.database.command_args(&query).success_stdout();
    assert_eq!(query_ids(&fallback), ["FOO-0003", "FOO-0002", "FOO-0001"]);
}
