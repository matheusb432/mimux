#[cfg(target_os = "linux")]
use expectrl::Expect as _;

use super::support::{ManagedProject, command, project_id};

#[test]
fn unknown_root_commands_use_clap_diagnostics_without_connecting() {
    let runtime = tempfile::tempdir().unwrap();
    for (word, tip) in [
        ("sample/project", None),
        ("doctr", Some("tip: a similar subcommand exists: 'doctor'")),
    ] {
        let output = command()
            .env("MIMUX_RUNTIME_DIR", runtime.path())
            .arg(word)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2), "{word}");
        assert_eq!(output.stdout, b"");
        let error = String::from_utf8(output.stderr).unwrap();
        assert!(
            error.starts_with(&format!("error: unrecognized subcommand '{word}'\n")),
            "{error}"
        );
        if let Some(tip) = tip {
            assert!(error.contains(tip), "{error}");
        }
        assert!(error.contains("Usage: pwf [OPTIONS] <COMMAND>"), "{error}");
        assert!(
            error.contains("For more information, try '--help'."),
            "{error}"
        );
    }
}

#[test]
fn runtime_errors_use_clap_with_the_selected_command_context() {
    let runtime = tempfile::tempdir().unwrap();
    let output = command()
        .env_remove("NO_COLOR")
        .env("MIMUX_RUNTIME_DIR", runtime.path())
        .args(["task", "list"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(69));
    assert_eq!(output.stdout, b"");
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(
        error.starts_with(&format!(
            "error: no mimux server on port 7681: {} does not exist",
            runtime.path().join("7681").join("mimux.sock").display()
        )),
        "{error}"
    );
    assert!(error.contains("the server wrote nothing"), "{error}");
    assert!(error.contains("Usage: pwf task list"), "{error}");
    assert!(
        error.contains("For more information, try '--help'."),
        "{error}"
    );
    assert!(!error.contains('\x1b'));
}

#[test]
fn the_port_flag_reaches_only_the_instance_it_names() {
    let fixture = ManagedProject::new(&project_id("PRT").unwrap(), "ports").unwrap();
    let served = fixture
        .database
        .command()
        .args(["project", "ls"])
        .output()
        .unwrap();
    assert!(
        served.status.success(),
        "{}",
        String::from_utf8_lossy(&served.stderr)
    );

    let other = fixture
        .database
        .command()
        .args(["--port", "7683", "project", "ls"])
        .output()
        .unwrap();

    assert_eq!(other.status.code(), Some(69));
    let error = String::from_utf8(other.stderr).unwrap();
    assert!(
        error.starts_with("error: no mimux server on port 7683: "),
        "{error}"
    );
}

#[test]
#[cfg(unix)]
fn client_config_socket_path_reaches_a_forwarded_endpoint() {
    use std::os::unix::fs::PermissionsExt as _;

    let fixture = ManagedProject::new(&project_id("FWD").unwrap(), "forwarded").unwrap();
    let forward = tempfile::tempdir().unwrap();
    std::fs::set_permissions(forward.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let socket = forward.path().join("remote.sock");
    std::os::unix::fs::symlink(fixture.database.server_socket_path().unwrap(), &socket).unwrap();
    let mut command = fixture.database.command();
    command
        .env_remove("MIMUX_RUNTIME_DIR")
        .env("XDG_RUNTIME_DIR", forward.path().join("isolated-runtime"))
        .args(["task", "add", "fwd", "created through the forward"]);
    let missing_forward = command.output().unwrap();
    assert_eq!(missing_forward.status.code(), Some(69));

    fixture
        .database
        .write_client_config(&format!(
            "socket_path = {:?}\nbox_name = \"laptop\"\n",
            socket.display().to_string()
        ))
        .unwrap();
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("FWD-0001"));

    fixture
        .database
        .write_client_config("box_name = \"two words\"\n")
        .unwrap();
    let output = command.output().unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("box_name"));
}

#[test]
#[cfg(target_os = "linux")]
fn clap_errors_color_only_terminal_stderr_and_respect_no_color() {
    let fixture = ManagedProject::new(&project_id("ABC").unwrap(), "sample-project").unwrap();
    for args in [["task", "unknown"], ["get", "ABC-0001"]] {
        for no_color in [false, true] {
            let mut command = fixture.database.command_args(&args);
            command.env("TERM", "xterm-256color");
            if !no_color {
                command.env_remove("NO_COLOR");
            }
            let mut session = expectrl::Session::spawn(command).unwrap();
            session.set_expect_timeout(Some(std::time::Duration::from_secs(10)));
            let capture = session.expect(expectrl::Eof).unwrap();
            let output = String::from_utf8_lossy(capture.get(0).unwrap());
            let plain = dialoguer::console::strip_ansi_codes(&output);
            assert!(plain.starts_with("error: "), "{output:?}");
            assert!(plain.contains("Usage: pwf task"), "{output:?}");
            assert_eq!(output.contains('\x1b'), !no_color, "{output:?}");
            if !no_color {
                let style = clap_cargo::style::CLAP_STYLING.get_error();
                assert!(
                    output.starts_with(&format!("{style}error:{style:#}")),
                    "{output:?}"
                );
            }
            assert!(matches!(
                session.get_process().wait().unwrap(),
                expectrl::process::unix::WaitStatus::Exited(_, 1 | 2)
            ));
        }
    }
}

#[test]
fn unknown_project_ids_suggest_only_a_unique_eligible_id() {
    use super::support::CommandTestExt as _;
    let fixture = ManagedProject::new(&project_id("ABC").unwrap(), "sample-project").unwrap();
    for args in [
        vec!["bac"],
        vec!["task", "list", "--project", "bac"],
        vec!["task", "add", "bac", "sample"],
        vec!["clone", "ABC-0001", "--project", "bac"],
        vec!["note", "add", "bac", "sample / content"],
        vec!["note", "bac"],
    ] {
        let output = fixture.database.command_args(&args).output().unwrap();
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert_eq!(output.stdout, b"");
        let error = String::from_utf8(output.stderr).unwrap();
        assert!(error.starts_with("error: invalid value 'bac'"), "{error}");
        assert!(
            error.contains("tip: a similar value exists: 'abc'"),
            "{error}"
        );
        assert!(
            error.contains("[possible values: \"ABC (sample-project)\"]"),
            "{error}"
        );
        assert!(!error.contains('\x1b'));
    }
    assert_eq!(
        fixture
            .database
            .command_args(&["abc", "--long=json"])
            .success_json(),
        serde_json::json!([])
    );
    let other = tempfile::tempdir().unwrap();
    let tasks = other.path().join("tasks");
    std::fs::create_dir_all(&tasks).unwrap();
    fixture.database.add_directory_project(
        &project_id("ABD").unwrap(),
        "second-project",
        other.path(),
        &tasks,
    );
    let error = fixture.database.command_args(&["abe"]).output().unwrap();
    let error = String::from_utf8(error.stderr).unwrap();
    assert!(!error.contains("tip:"), "{error}");
    fixture
        .database
        .command_args(&["project", "pause", "ABD", "--json"])
        .success_json();
    let error = fixture.database.command_args(&["abe"]).output().unwrap();
    let error = String::from_utf8(error.stderr).unwrap();
    assert!(
        error.contains("tip: a similar value exists: 'abc'"),
        "{error}"
    );
    for input in ["zzz", "abd"] {
        let output = fixture.database.command_args(&[input]).output().unwrap();
        assert_eq!(output.status.code(), Some(2));
        let error = String::from_utf8(output.stderr).unwrap();
        if input == "zzz" {
            assert!(!error.contains("tip:"), "{error}");
        }
        assert!(!error.contains("second-project"), "{error}");
    }
}

#[test]
fn explicit_project_arguments_accept_titles_ignoring_case() {
    use super::support::CommandTestExt as _;
    let fixture = ManagedProject::new(&project_id("ABC").unwrap(), "sample-project").unwrap();
    fixture
        .database
        .command_args(&["task", "add", "Sample-Project", "First"])
        .success_stdout();
    for args in [
        vec!["sample-project", "--long=json"],
        vec!["task", "list", "--project", "SAMPLE-PROJECT", "--long=json"],
        vec![
            "task",
            "query",
            "first",
            "-p",
            "sample-project",
            "--long=json",
        ],
    ] {
        let listed = fixture.database.command_args(&args).success_json();
        assert_eq!(listed[0]["id"], "ABC-0001", "{args:?}");
    }
    fixture
        .database
        .command_args(&["note", "add", "sample-project", "Caching / Prefer reads."])
        .success_stdout();
    let project = fixture
        .database
        .command_args(&["project", "get", "sample-project"])
        .success_json();
    assert_eq!(project["id"], "ABC");

    let output = fixture
        .database
        .command_args(&["task", "list", "--project", "sample/project"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(
        error.starts_with("error: invalid value 'sample/project'"),
        "{error}"
    );
    assert!(error.contains("expected a project ID or name"), "{error}");

    let output = fixture
        .database
        .command_args(&["task", "list", "--project", "sample-projet"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(
        error.contains("tip: a similar value exists: 'sample-project'"),
        "{error}"
    );
}
