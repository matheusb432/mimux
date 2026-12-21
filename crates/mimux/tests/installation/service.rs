//! Setup, service lifecycle, and autostart against the stand-in `systemctl`, and the checks that
//! refuse a broken configuration, runtime, or database before changing anything.

use super::*;

#[test]
fn installed_commands_report_the_release_and_any_build_commit() -> TestResult {
    let fixture = Fixture::new()?;
    let version = env!("CARGO_PKG_VERSION");
    let commit = option_env!("MIMUX_BUILD_COMMIT").unwrap_or_default().trim();
    for (program, path) in [
        ("mimux", env!("CARGO_BIN_EXE_mimux")),
        ("mimux-server", env!("CARGO_BIN_EXE_mimux-server")),
    ] {
        let output = fixture
            .command(Path::new(path))?
            .env("MIMUX_BUILD_COMMIT", "runtime-value")
            .arg("--version")
            .output()?;
        assert!(output.status.success(), "{}", stderr(&output));
        assert!(output.stderr.is_empty(), "{}", stderr(&output));
        let expected = if commit.is_empty() {
            format!("{program} {version}\n")
        } else {
            format!("{program} {version} ({commit})\n")
        };
        assert_eq!(String::from_utf8(output.stdout)?, expected);
    }
    Ok(())
}

fn first_run_fixture() -> TestResult<Fixture> {
    let mut fixture = Fixture::new()?;
    fixture.home = fixture.directory.path().to_owned();
    for program in ["systemd-run", "claude", "codex"] {
        fixture.write_executable(program, "#!/bin/sh\nexit 64\n")?;
    }
    fixture.write_executable(
        "hc",
        "#!/bin/sh\n[ \"$*\" = \"--version\" ] || exit 64\nprintf 'hc 1.0\\n'\n",
    )?;
    Ok(fixture)
}

fn setup_in_terminal(fixture: &Fixture, directory: &Path, answers: &str) -> TestResult<Output> {
    use std::io::Write as _;

    let pty = nix::pty::openpty(None, None)?;
    let mut controller = fs::File::from(pty.master);
    let terminal = fs::File::from(pty.slave);
    controller.write_all(answers.as_bytes())?;
    Ok(fixture
        .command(Path::new("timeout"))?
        .args(["30", env!("CARGO_BIN_EXE_mimux"), "setup", "--name", "desk"])
        .current_dir(directory)
        .stdin(terminal.try_clone()?)
        .stdout(terminal)
        .output()?)
}

#[test]
fn scripted_setup_prefers_tmux_and_skips_the_directory_even_with_hc() -> TestResult {
    for lifecycle in ["tmux", "shell"] {
        let fixture = first_run_fixture()?;
        if lifecycle == "shell" {
            fixture.write_executable("tmux", "#!/bin/sh\nexit 64\n")?;
        }
        let setup = fixture.run(Path::new(env!("CARGO_BIN_EXE_mimux")), &["setup"])?;
        assert!(setup.status.success(), "{}", stderr(&setup));
        assert!(setup.stderr.is_empty(), "{}", stderr(&setup));
        let server = fixture.start_server()?;
        let settings = fixture.api_json(server.port, &["settings", "get"])?;
        assert_eq!(settings["configured_terminal_shell_lifecycle"], lifecycle);
        assert_eq!(settings["active_terminal_shell_lifecycle"], lifecycle);
        let active = fixture.api_json(server.port, &["profile", "active"])?;
        assert_eq!(active["name"], "Default");
        assert_eq!(active["projects"], serde_json::json!([]));
    }
    Ok(())
}

#[test]
fn interactive_setup_adds_the_chosen_directory_once_and_keeps_later_edits() -> TestResult {
    let fixture = first_run_fixture()?;
    let directory = fixture.home.join("my-project");
    fs::create_dir(&directory)?;
    let setup = setup_in_terminal(&fixture, &directory, "shell\nyes\n")?;
    let prompt = stderr(&setup);
    assert!(setup.status.success(), "{prompt}");
    assert!(prompt.contains("tmux ls"), "{prompt}");
    assert!(prompt.contains("herdr-core"), "{prompt}");
    assert!(prompt.contains("my-project"), "{prompt}");
    let server = fixture.start_server()?;
    let port = server.port;
    let settings = fixture.api_json(port, &["settings", "get"])?;
    assert_eq!(settings["active_terminal_shell_lifecycle"], "shell");
    let active = fixture.api_json(port, &["profile", "active"])?;
    assert_eq!(active["projects"], serde_json::json!(["MPRJ"]));
    let project = fixture.api_json(port, &["project", "get", "MPRJ"])?;
    assert_eq!(project["directory"], directory.to_string_lossy().as_ref());
    assert_eq!(project["mux_session_name"], "my-project");

    fixture.api_success(port, &["settings", "shell-lifecycle", "tmux"])?;
    let id = result_id(&active)?;
    fixture.api_success(port, &["profile", "projects", "remove", &id, "MPRJ"])?;
    drop(server);
    let repeated = setup_in_terminal(&fixture, &directory, "yes\n\x04")?;
    assert!(repeated.status.success(), "{}", stderr(&repeated));
    let tmux = fs::read_to_string(fixture.xdg_config_home.join("tmux/tmux.conf"))?;
    assert!(tmux.contains("mimux-keys.conf"), "{tmux}");
    let server = fixture.start_server()?;
    let settings = fixture.api_json(server.port, &["settings", "get"])?;
    assert_eq!(settings["active_terminal_shell_lifecycle"], "tmux");
    let active = fixture.api_json(server.port, &["profile", "active"])?;
    assert_eq!(result_id(&active)?, id);
    assert_eq!(active["projects"], serde_json::json!([]));
    Ok(())
}

#[test]
fn interactive_setup_prefers_herdr_core_and_can_choose_tmux_without_bindings() -> TestResult {
    for (answers, has_hc, lifecycle) in [
        ("\n\n\x04", true, "herdr-core"),
        ("tmux\nn\nn\n\x04", true, "tmux"),
        ("\n\n\n\x04", false, "tmux"),
    ] {
        let fixture = first_run_fixture()?;
        if !has_hc {
            fixture.write_executable("hc", "#!/bin/sh\nexit 64\n")?;
        }
        let setup = setup_in_terminal(&fixture, &fixture.home, answers)?;
        assert!(setup.status.success(), "{}", stderr(&setup));
        assert_eq!(stderr(&setup).contains("Alt+w"), lifecycle == "tmux");
        assert!(!fixture.home.join(".tmux.conf").exists());
        assert!(!fixture.xdg_config_home.join("tmux/tmux.conf").exists());
        let server = fixture.start_server()?;
        let settings = fixture.api_json(server.port, &["settings", "get"])?;
        assert_eq!(settings["active_terminal_shell_lifecycle"], lifecycle);
        let active = fixture.api_json(server.port, &["profile", "active"])?;
        assert_eq!(active["projects"], serde_json::json!([]));
    }
    Ok(())
}

#[test]
fn interactive_setup_refuses_an_unavailable_lifecycle_before_registration() -> TestResult {
    let fixture = first_run_fixture()?;
    fixture.write_executable("hc", "#!/bin/sh\nexit 64\n")?;
    let setup = setup_in_terminal(&fixture, &fixture.home, "herdr-core\n\x04")?;
    assert_eq!(setup.status.code(), Some(2), "{}", stderr(&setup));
    assert!(!fixture.config.exists());
    assert!(!fixture.systemctl_log.exists());
    Ok(())
}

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

    for arguments in [&["setup", "--name", "desk"][..], &["setup"][..]] {
        let output = fixture.run(mimux, arguments)?;
        assert!(output.status.success(), "{}", stderr(&output));
        assert_eq!(printed_machine_name(&output)?, "desk");
    }

    assert_eq!(
        fs::read_to_string(&fixture.config)?,
        "[server]\nport = 7681\n\n[remote]\nname = \"desk\"\n"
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
fn setup_names_the_machine_so_the_service_it_registers_starts_healthy() -> TestResult {
    let fixture = Fixture::new()?;
    let service = fixture.run_service_units()?;
    let mimux = Path::new(env!("CARGO_BIN_EXE_mimux"));
    let port = unused_port()?.to_string();

    let set_up = fixture.run(mimux, &["--port", &port, "setup"])?;
    assert!(set_up.status.success(), "{}", stderr(&set_up));
    let up = fixture.run(mimux, &["up"])?;
    assert!(up.status.success(), "{}", stderr(&up));

    let report = wait_for_status(&fixture, &service, 0)?;
    assert_eq!(report["state"], "healthy");
    assert_eq!(report["port"].to_string(), port);
    assert!(fixture.run(mimux, &["down"])?.status.success());
    wait_for_status(&fixture, &service, 3)?;
    Ok(())
}

#[test]
fn connect_starts_a_server_named_as_requested_and_prints_the_name() -> TestResult {
    let fixture = Fixture::new()?;
    let _service = fixture.run_service_units()?;
    let mimux = Path::new(env!("CARGO_BIN_EXE_mimux"));
    let port = unused_port()?.to_string();

    let connected = fixture.run(
        mimux,
        &["--port", &port, "connect", "--no-open", "--name", "desk"],
    )?;

    assert!(connected.status.success(), "{}", stderr(&connected));
    let printed = String::from_utf8(connected.stdout)?;
    assert!(printed.starts_with("Machine name: desk\n"), "{printed}");
    assert!(
        printed.contains("/settings/connections#setup="),
        "{printed}"
    );
    assert!(fs::read_to_string(&fixture.config)?.contains("[remote]\nname = \"desk\"\n"));
    let renamed = fixture.run(mimux, &["connect", "--no-open", "--name", "studio"])?;
    assert_eq!(renamed.status.code(), Some(4), "{}", stderr(&renamed));
    assert!(stderr(&renamed).contains("mimux setup --name studio"));
    Ok(())
}

#[test]
fn pairing_names_the_command_that_gets_mimux_ready_for_it() -> TestResult {
    let fixture = Fixture::new()?;
    let service = fixture.run_service_units()?;
    let mimux = Path::new(env!("CARGO_BIN_EXE_mimux"));
    let port = unused_port()?.to_string();
    let refusal = || -> TestResult<String> {
        let output = fixture.run(mimux, &["--port", &port, "pair"])?;
        assert_eq!(output.status.code(), Some(5), "{}", stderr(&output));
        Ok(stderr(&output))
    };
    let not_running = "mimux: Mimux isn't running. Start it with `mimux up`.\n";

    assert_eq!(
        refusal()?,
        "mimux: Mimux isn't set up yet. Run `mimux setup`.\n"
    );
    let set_up = fixture.run(mimux, &["--port", &port, "setup", "--name", "desk"])?;
    assert!(set_up.status.success(), "{}", stderr(&set_up));
    assert_eq!(refusal()?, not_running);
    let connected = fixture.run(mimux, &["connect", "--no-open"])?;
    assert!(connected.status.success(), "{}", stderr(&connected));
    assert_eq!(
        refusal()?,
        "mimux: Phone access is off. Run `mimux tailscale enable`, then `mimux pair`.\n"
    );
    assert!(fixture.run(mimux, &["down"])?.status.success());
    wait_for_status(&fixture, &service, 3)?;
    assert_eq!(refusal()?, not_running);
    Ok(())
}

#[test]
fn up_suggests_connecting_until_a_device_is_paired() -> TestResult {
    let fixture = Fixture::new()?;
    let mimux = Path::new(env!("CARGO_BIN_EXE_mimux"));
    let suggests = || -> TestResult<bool> {
        let output = fixture.run(mimux, &["up"])?;
        assert!(output.status.success(), "{}", stderr(&output));
        Ok(String::from_utf8(output.stdout)?.contains("Next: `mimux connect`"))
    };
    assert!(fixture.run(mimux, &["setup"])?.status.success());

    assert!(suggests()?, "before the first start");
    fixture.migrate_database()?;
    assert!(suggests()?, "without a paired device");
    fixture.execute_sql(
        "INSERT INTO paired_device (device_id, credential_hash, label, origin, created_at) \
         VALUES (lower(hex(randomblob(16))), randomblob(32), 'Phone', 'https://desk.example', 1)",
    )?;
    assert!(!suggests()?, "with a paired device");
    Ok(())
}

#[test]
fn setup_suggests_installing_agent_hooks_only_where_agents_would_show() -> TestResult {
    let fixture = Fixture::new()?;
    let mimux = Path::new(env!("CARGO_BIN_EXE_mimux"));
    let setup = || -> TestResult<String> {
        let output = fixture.run(mimux, &["setup"])?;
        assert!(output.status.success(), "{}", stderr(&output));
        Ok(String::from_utf8(output.stdout)?)
    };
    let command = "mimux agents install";

    assert!(!setup()?.contains(command), "without an agent");
    fs::create_dir(fixture.home.join(".claude"))?;
    assert!(setup()?.ends_with("\nTo see Claude Code in Mimux: mimux agents install\n"));
    fs::create_dir(fixture.home.join(".codex"))?;
    assert!(setup()?.contains("To see Claude Code and Codex in Mimux: "));

    fixture.migrate_database()?;
    fixture.set_terminal_shell_lifecycle("shell")?;
    assert!(!setup()?.contains(command), "plain shells report no agents");
    fixture.set_terminal_shell_lifecycle("tmux")?;
    assert!(setup()?.contains(command));
    assert!(fixture.run(mimux, &["agents", "install"])?.status.success());
    assert!(!setup()?.contains(command), "once installed");
    Ok(())
}

#[test]
fn setup_needs_a_name_while_other_machines_are_listed() -> TestResult {
    let fixture = Fixture::new()?;
    fs::create_dir_all(fixture.config.parent().ok_or("config has no parent")?)?;
    fs::write(&fixture.config, "[remote]\nhosts = [\"notebook\"]\n")?;
    let mimux = Path::new(env!("CARGO_BIN_EXE_mimux"));

    let unnamed = fixture.run(mimux, &["setup"])?;
    assert_eq!(unnamed.status.code(), Some(2), "{}", stderr(&unnamed));
    assert!(stderr(&unnamed).contains("--name"));
    assert!(!fixture.systemctl_log.exists());

    let named = fixture.run(mimux, &["setup", "--name", "desk"])?;
    assert!(named.status.success(), "{}", stderr(&named));
    assert_eq!(printed_machine_name(&named)?, "desk");
    assert_eq!(
        fs::read_to_string(&fixture.config)?,
        "[remote]\nhosts = [\"notebook\"]\nname = \"desk\"\n\n[server]\nport = 7681\n"
    );
    Ok(())
}

#[test]
fn setup_replaces_a_malformed_machine_name_only_when_given_one() -> TestResult {
    let mimux = Path::new(env!("CARGO_BIN_EXE_mimux"));
    for malformed in ["name = \"my desk\"", "name = 7"] {
        let fixture = Fixture::new()?;
        fs::create_dir_all(fixture.config.parent().ok_or("config has no parent")?)?;
        fs::write(&fixture.config, format!("[remote]\n{malformed}\n"))?;

        let unnamed = fixture.run(mimux, &["setup"])?;
        assert_eq!(unnamed.status.code(), Some(2), "{}", stderr(&unnamed));
        assert!(
            stderr(&unnamed).contains("--name NAME"),
            "{}",
            stderr(&unnamed)
        );
        assert!(!fixture.systemctl_log.exists());

        let named = fixture.run(mimux, &["setup", "--name", "desk"])?;
        assert!(named.status.success(), "{}", stderr(&named));
        assert_eq!(
            fs::read_to_string(&fixture.config)?,
            "[remote]\nname = \"desk\"\n\n[server]\nport = 7681\n",
            "{malformed}"
        );
    }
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

/// The name setup reports giving this machine.
fn printed_machine_name(output: &Output) -> TestResult<String> {
    let stdout = String::from_utf8(output.stdout.clone())?;
    let line = stdout
        .lines()
        .find_map(|line| line.strip_prefix("Machine name: "))
        .ok_or_else(|| format!("setup printed no machine name: {stdout}"))?;
    Ok(line
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_owned())
}

/// Polls `mimux status --json` until it exits with `exit_code`, which the service needs some
/// seconds to reach while the server creates its database.
pub(super) fn wait_for_status(
    fixture: &Fixture,
    service: &ServiceProcess,
    exit_code: i32,
) -> TestResult<serde_json::Value> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        let status = fixture.run(
            Path::new(env!("CARGO_BIN_EXE_mimux")),
            &["status", "--json"],
        )?;
        // TCP ownership can make status healthy before the server binds WebTransport UDP.
        if status.status.code() == Some(exit_code) && (exit_code != 0 || service.announced_ready())
        {
            return Ok(serde_json::from_slice(&status.stdout)?);
        }
        if std::time::Instant::now() >= deadline {
            return Err(format!(
                "service did not reach status {exit_code} within a minute: {}\nserver log:\n{}",
                String::from_utf8_lossy(&status.stdout),
                service.log()
            )
            .into());
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

fn matching_binary(name: &str, succeeds: bool) -> String {
    let final_command = if succeeds { "exit 0" } else { "exit 23" };
    format!(
        "#!/bin/sh\nif [ \"${{1-}}\" = \"--version\" ]; then printf '{name} {} (abc01234)\\n'; exit 0; fi\n{final_command}\n",
        env!("CARGO_PKG_VERSION")
    )
}
