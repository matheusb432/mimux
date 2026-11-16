//! Setup, service lifecycle, and autostart against the stand-in `systemctl`, and the checks that
//! refuse a broken configuration, runtime, or database before changing anything.

use super::*;

#[test]
fn terminal_attach_help_needs_no_configuration_or_service() -> TestResult {
    let fixture = Fixture::new()?;
    let mimux = Path::new(env!("CARGO_BIN_EXE_mimux"));
    let output = fixture.run(mimux, &["terminal", "attach", "--help"])?;
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(!fixture.config.exists());
    assert!(!fixture.systemctl_log.exists());
    Ok(())
}

#[test]
fn setup_is_repeatable_and_registers_a_stopped_service_without_tailscale() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.write_executable("tmux", "#!/bin/sh\nexit 64\n")?;
    let mimux = Path::new(env!("CARGO_BIN_EXE_mimux"));

    for _ in 0..2 {
        let output = fixture.run(mimux, &["setup"])?;
        assert!(output.status.success(), "{}", stderr(&output));
    }

    assert_eq!(
        fs::read_to_string(&fixture.config)?,
        "[server]\nport = 7681\n"
    );
    assert!(!fixture.data_home.join("mimux/mimux.db").exists());
    let unit = fs::read_to_string(fixture.unit_path())?;
    assert!(unit.contains(env!("CARGO_BIN_EXE_mimux-server")), "{unit}");
    assert!(unit.contains("--port 7681"), "{unit}");
    assert!(!unit.contains("WantedBy="), "{unit}");
    assert!(!unit.contains("tailscale"), "{unit}");
    assert!(!fixture.service_state.exists());
    Ok(())
}

#[test]
fn lifecycle_and_autostart_are_explicit_independent_commands() -> TestResult {
    let fixture = Fixture::new()?;
    let mimux = Path::new(env!("CARGO_BIN_EXE_mimux"));
    assert!(fixture.run(mimux, &["setup"])?.status.success());
    fixture.migrate_database()?;

    assert!(fixture.run(mimux, &["up"])?.status.success());
    assert_eq!(fs::read_to_string(&fixture.service_state)?, "running\n");
    assert!(fixture.run(mimux, &["down"])?.status.success());
    assert_eq!(fs::read_to_string(&fixture.service_state)?, "stopped\n");

    assert!(
        fixture
            .run(mimux, &["autostart", "enable"])?
            .status
            .success()
    );
    assert!(fs::read_to_string(fixture.unit_path())?.contains("WantedBy="));
    assert_eq!(fixture.system_settings()?, ("shell".to_owned(), true));
    assert!(fixture.run(mimux, &["setup"])?.status.success());
    assert!(fs::read_to_string(fixture.unit_path())?.contains("WantedBy="));
    assert_eq!(fixture.system_settings()?, ("shell".to_owned(), true));
    assert!(
        fixture
            .run(mimux, &["autostart", "disable"])?
            .status
            .success()
    );
    assert!(!fs::read_to_string(fixture.unit_path())?.contains("WantedBy="));
    assert_eq!(fixture.system_settings()?, ("shell".to_owned(), false));

    assert!(
        !fixture.systemctl_log.exists()
            || !fs::read_to_string(&fixture.systemctl_log)?.contains("tailscale")
    );
    Ok(())
}

#[test]
fn setup_requires_a_multiplexer_only_when_the_existing_database_selects_it() -> TestResult {
    for (lifecycle, executable, version_command) in [
        ("tmux", "tmux", "tmux -V"),
        ("herdr-core", "hc", "hc --version"),
    ] {
        let fixture = Fixture::new()?;
        let mimux = Path::new(env!("CARGO_BIN_EXE_mimux"));
        assert!(fixture.run(mimux, &["setup"])?.status.success());
        fixture.migrate_database()?;
        fixture.set_terminal_shell_lifecycle(lifecycle)?;
        fixture.write_executable(executable, "#!/bin/sh\nexit 64\n")?;

        let output = fixture.run(mimux, &["setup"])?;

        assert_eq!(output.status.code(), Some(5), "{}", stderr(&output));
        assert!(stderr(&output).contains(version_command));
        assert_eq!(fixture.system_settings()?, (lifecycle.to_owned(), false));
    }
    Ok(())
}

#[test]
fn down_remains_available_when_configuration_is_invalid() -> TestResult {
    let fixture = Fixture::new()?;
    fs::create_dir_all(fixture.config.parent().unwrap())?;
    fs::write(&fixture.config, "[server]\nport = 0\n")?;

    let output = fixture.run(Path::new(env!("CARGO_BIN_EXE_mimux")), &["down"])?;

    assert!(output.status.success(), "{}", stderr(&output));
    Ok(())
}

#[test]
fn setup_rejects_mismatched_or_partial_runtime_before_mutation() -> TestResult {
    let fixture = Fixture::new()?;
    let mismatched =
        fixture.isolated_runtime(Some("#!/bin/sh\nprintf 'mimux-server 9.9.9\\n'\n"))?;

    let output = fixture.run(&mismatched, &["setup"])?;
    assert_eq!(output.status.code(), Some(5), "{}", stderr(&output));
    assert!(stderr(&output).contains("does not match"));
    assert!(!fixture.config.exists());
    assert!(!fixture.unit_path().exists());
    assert!(!fixture.systemctl_log.exists());

    let partial_fixture = Fixture::new()?;
    let partial = partial_fixture.isolated_runtime(None)?;
    let output = partial_fixture.run(&partial, &["setup"])?;
    assert_eq!(output.status.code(), Some(5), "{}", stderr(&output));
    assert!(stderr(&output).contains("mimux-server"));
    assert!(!partial_fixture.systemctl_log.exists());
    Ok(())
}

#[test]
fn database_preflight_failure_leaves_an_existing_service_running_and_unchanged() -> TestResult {
    let fixture = Fixture::new()?;
    let server = matching_binary("mimux-server", true);
    let mimux = fixture.isolated_runtime(Some(&server))?;
    let unit = fixture.unit_path();
    fs::create_dir_all(unit.parent().unwrap())?;
    fs::write(&unit, "old unit\n")?;
    fs::write(&fixture.service_state, "running\n")?;
    fs::create_dir_all(fixture.database_path().parent().unwrap())?;
    fs::write(fixture.database_path(), "not a sqlite database")?;

    let output = fixture.run(&mimux, &["setup"])?;

    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert!(stderr(&output).contains("opening the Mimux database"));
    assert_eq!(fs::read_to_string(&fixture.service_state)?, "running\n");
    assert_eq!(fs::read_to_string(unit)?, "old unit\n");
    assert!(!fixture.config.exists());
    assert!(!fixture.systemctl_log.exists());
    Ok(())
}

fn matching_binary(name: &str, succeeds: bool) -> String {
    let final_command = if succeeds { "exit 0" } else { "exit 23" };
    format!(
        "#!/bin/sh\nif [ \"${{1-}}\" = \"--version\" ]; then printf '{name} {}\\n'; exit 0; fi\n{final_command}\n",
        env!("CARGO_PKG_VERSION")
    )
}
