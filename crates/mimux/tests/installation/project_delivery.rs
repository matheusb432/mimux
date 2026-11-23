//! `project deliver` against the project setting a real server holds, with a stand-in
//! `mimux-server` beside the CLI that records the delivery it was asked for.

use super::*;

/// Reports the version setup expects and records each delivery's directory and arguments.
fn recording_server(log: &Path) -> String {
    format!(
        "#!/bin/sh\nif [ \"${{1-}}\" = \"--version\" ]; then printf 'mimux-server {}\\n'; exit 0; fi\n\
         printf '%s|%s\\n' \"$PWD\" \"$*\" >> '{}'\n",
        env!("CARGO_PKG_VERSION"),
        log.display()
    )
}

fn add_project(
    fixture: &Fixture,
    port: u16,
    id: &str,
    directory: &Path,
    delivery: &str,
) -> TestResult {
    fs::create_dir_all(directory)?;
    let payload = serde_json::json!({
        "id": id,
        "display_name": id,
        "directory": directory,
        "mux_session_name": id.to_lowercase(),
        "build_delivery": delivery,
    })
    .to_string();
    let added = fixture.project_command(port, &["add", &payload])?;
    assert!(added.status.success(), "{}", stderr(&added));
    Ok(())
}

#[test]
fn delivery_runs_for_projects_with_it_on_and_stops_where_it_is_off_or_nested() -> TestResult {
    let fixture = Fixture::new()?;
    let server = fixture.start_server()?;
    let projects = fixture.directory.path().join("projects");
    let delivered = projects.join("acme");
    let held = projects.join("held");
    add_project(&fixture, server.port, "ACM", &delivered, "on")?;
    add_project(&fixture, server.port, "HLD", &held, "off")?;
    let log = fixture.directory.path().join("deliveries.log");
    let mimux = fixture.isolated_runtime(Some(&recording_server(&log)))?;
    let deliver = |directory: &Path, environment: &[(&str, &str)]| -> TestResult<Output> {
        Ok(fixture
            .command(&mimux)?
            .current_dir(directory)
            .env("MIMUX_DATABASE_PATH", fixture.database_path())
            .envs(environment.iter().copied())
            .args(["--port", &server.port.to_string(), "project", "deliver"])
            .args([
                "--dry-run",
                "--artifact",
                "target/release/acme",
                "--",
                "just",
                "update",
                "--fast",
            ])
            .output()?)
    };

    let output = deliver(&delivered, &[])?;
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(
        fs::read_to_string(&log)?,
        format!(
            "{}|deliver --dry-run --artifact target/release/acme -- just update --fast\n",
            delivered.display()
        )
    );
    fs::remove_file(&log)?;

    let worktree = projects.join("held.feature");
    fs::create_dir_all(&worktree)?;
    for directory in [&held, &worktree] {
        let output = deliver(directory, &[])?;
        assert!(output.status.success(), "{}", stderr(&output));
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            stdout.contains("build delivery is off for project HLD"),
            "{stdout}{}",
            stderr(&output)
        );
    }

    let output = deliver(&delivered, &[("MIMUX_BUILD_DELIVERY_SOURCE", "tower")])?;
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(
        String::from_utf8(output.stdout)?,
        "other boxes not updated: box tower started this delivery\n"
    );
    assert!(!log.exists());
    Ok(())
}
