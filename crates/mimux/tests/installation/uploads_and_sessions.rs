//! Uploads, including from standard input, and session commands against the filesystem and
//! processes.

use super::*;

#[test]
fn upload_and_session_api_commands_preserve_filesystem_and_process_semantics() -> TestResult {
    use serde_json::json;

    let fixture = Fixture::new()?;
    let server = fixture.start_server()?;
    let port = server.port;
    let source = fixture.directory.path().join("note.md");
    fs::write(&source, "CLI upload\n")?;
    let destination = fixture.directory.path().join("uploads");
    fs::create_dir_all(&destination)?;
    let uploaded = fixture.api_json(
        port,
        &[
            "file",
            "upload",
            source.to_str().ok_or("non-UTF8 source")?,
            "--to",
            destination.to_str().ok_or("non-UTF8 destination")?,
            "--json",
        ],
    )?;
    assert_eq!(
        fs::read_to_string(uploaded["path"].as_str().ok_or("missing upload path")?)?,
        "CLI upload\n"
    );
    fixture.api_failure(
        port,
        &[
            "file",
            "upload",
            source.to_str().ok_or("non-UTF8 source")?,
            "--to",
            destination.to_str().ok_or("non-UTF8 destination")?,
        ],
        4,
    )?;
    let directory = fixture.directory.path().join("project");
    fs::create_dir_all(&directory)?;
    let payload = json!({"id": "MUX", "display_name": "Mimux", "directory": directory, "mux_session_name": "mimux"}).to_string();
    fixture.api_success(port, &["project", "add", &payload])?;
    let destination = directory.join(".mimux/uploaded");
    let uploaded = fixture.api_json(
        port,
        &[
            "project",
            "upload",
            "MUX",
            source.to_str().ok_or("non-UTF8 source")?,
            "--to",
            destination.to_str().ok_or("non-UTF8 destination")?,
            "--json",
        ],
    )?;
    assert_eq!(
        fs::read_to_string(
            uploaded["path"]
                .as_str()
                .ok_or("missing project upload path")?
        )?,
        "CLI upload\n"
    );
    assert_eq!(
        fs::read_to_string(directory.join(".mimux/.gitignore"))?,
        "*\n"
    );
    fixture.api_failure(
        port,
        &[
            "project",
            "upload",
            "MUX",
            source.to_str().ok_or("non-UTF8 source")?,
            "--to",
            directory.to_str().ok_or("non-UTF8 directory")?,
        ],
        4,
    )?;
    fixture.api_success(port, &["project", "sessions", "MUX", "mimux", "mimux-1"])?;
    let check = fixture.api_json(port, &["terminal", "check", "mimux"])?;
    assert!(check["live"].is_boolean());
    fixture.api_failure(port, &["terminal", "delete", "missing"], 6)?;
    assert!(!fixture.systemctl_log.exists());
    Ok(())
}

#[test]
fn project_uploads_read_standard_input_into_the_current_destination() -> TestResult {
    use serde_json::json;

    let fixture = Fixture::new()?;
    let server = fixture.start_server()?;
    let port = server.port;
    let directory = fixture.directory.path().join("project");
    fs::create_dir_all(&directory)?;
    let payload = json!({"id": "MUX", "display_name": "Mimux", "directory": directory, "mux_session_name": "mimux"}).to_string();
    fixture.api_success(port, &["project", "add", &payload])?;
    let uploaded = fixture.api_command_with_input(
        port,
        &[
            "project",
            "upload",
            "MUX",
            "-",
            "--name=-piped.md",
            "--json",
        ],
        b"piped upload\n",
    )?;
    assert!(uploaded.status.success(), "{}", stderr(&uploaded));
    assert_eq!(uploaded.stderr, b"");
    let uploaded: serde_json::Value = serde_json::from_slice(&uploaded.stdout)?;
    let path = directory.join(".mimux/uploaded/-piped.md");
    assert_eq!(uploaded, json!({"path": path, "size_bytes": 13}));
    assert_eq!(fs::read_to_string(path)?, "piped upload\n");
    Ok(())
}
