//! `mimux doctor` against broken setups, each on a free port, with stand-ins for every program it
//! asks, and `connect` reporting what it finds after a failed start.

use std::net::{TcpListener, UdpSocket};

use super::*;

/// A `tailscale` whose tailnet has `MagicDNS` on or off and serves nothing.
fn tailscale_stand_in(magic_dns: bool) -> String {
    format!(
        r#"#!/bin/sh
case "$*" in
  version) printf '1.102.2\n' ;;
  'status --json') printf '%s' '{{"BackendState":"Running","Self":{{"Online":true,"DNSName":"box.example.ts.net.","TailscaleIPs":["100.64.0.5"],"CapMap":{{"https":null}}}},"CurrentTailnet":{{"MagicDNSEnabled":{magic_dns}}},"CertDomains":["box.example.ts.net"]}}' ;;
  'serve status --json') printf '{{}}' ;;
  *) exit 64 ;;
esac
"#
    )
}

/// A CLI stand-in that reports `release` as clap's `--version` does.
fn module_cli(name: &str, release: &str) -> String {
    format!(
        "#!/bin/sh\n[ \"$*\" = --version ] && {{ printf '{name} {release}\\n'; exit 0; }}\nexit 64\n"
    )
}

/// A `systemctl` whose user service registers but fails to start.
const SYSTEMCTL_FAILING_START: &str = r#"#!/bin/sh
printf '%s\n' "$*" >> "$MIMUX_TEST_SYSTEMCTL_LOG"
unit="$XDG_CONFIG_HOME/systemd/user/mimux.service"
case "$*" in
  '--user status mimux') [ -f "$unit" ] || exit 4; exit 3 ;;
  '--user start mimux') printf 'Job for mimux.service failed.\n' >&2; exit 1 ;;
  '--user disable '* | '--user enable '* | '--user daemon-reload') ;;
  *) exit 64 ;;
esac
"#;

impl Fixture {
    fn doctor_command(&self, port: u16, arguments: &[&str]) -> TestResult<Command> {
        self.isolated_command(Path::new(env!("CARGO_BIN_EXE_mimux")), port, arguments)
    }

    /// `mimux` with only the stand-ins and the tools they run on `PATH`, so no program of this
    /// machine's answers, and no Claude Code or Codex home but the fixture's. The firewall check
    /// still reads this machine's ufw configuration, which turns it between PASS and WARN only, and
    /// the machine name's fix names this machine's host name when that is not a usable name.
    fn isolated_command(&self, mimux: &Path, port: u16, arguments: &[&str]) -> TestResult<Command> {
        let tools = self.directory.path().join("tools");
        if !tools.exists() {
            fs::create_dir_all(&tools)?;
            for tool in ["cat", "dirname"] {
                let path = ["/usr/bin", "/bin"]
                    .into_iter()
                    .map(|directory| Path::new(directory).join(tool))
                    .find(|path| path.exists())
                    .ok_or_else(|| format!("this machine has no {tool}"))?;
                std::os::unix::fs::symlink(path, tools.join(tool))?;
            }
        }
        let mut command = self.command(mimux)?;
        command
            .env(
                "PATH",
                std::env::join_paths([self.bin_directory.as_path(), tools.as_path()])?,
            )
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("CODEX_HOME")
            .args(["--port", &port.to_string()])
            .args(arguments);
        Ok(command)
    }

    fn doctor(&self, port: u16) -> TestResult<(Option<i32>, serde_json::Value)> {
        reported(self.doctor_command(port, &["doctor", "--json"])?)
    }

    fn hosted_releases(&self) -> TestResult<serde_json::Value> {
        let output = self
            .command(Path::new(env!("CARGO_BIN_EXE_mimux-server")))?
            .arg("doctor")
            .output()?;
        assert!(output.status.success(), "{}", stderr(&output));
        let report: serde_json::Value = serde_json::from_slice(&output.stdout)?;
        Ok(report["hosted_releases"].clone())
    }
}

fn reported(mut doctor: Command) -> TestResult<(Option<i32>, serde_json::Value)> {
    let output = doctor.output()?;
    Ok((
        output.status.code(),
        serde_json::from_slice(&output.stdout)?,
    ))
}

fn check<'a>(report: &'a serde_json::Value, id: &str) -> TestResult<&'a serde_json::Value> {
    report["checks"]
        .as_array()
        .and_then(|checks| checks.iter().find(|check| check["check"] == id))
        .ok_or_else(|| format!("the report has no {id} check: {report}").into())
}

fn text(value: &serde_json::Value) -> &str {
    value.as_str().unwrap_or_default()
}

#[test]
fn a_fresh_machine_fails_the_steps_setup_and_up_take() -> TestResult {
    let fixture = Fixture::new()?;
    let port = unused_port()?;

    let (code, report) = fixture.doctor(port)?;

    assert_eq!(code, Some(7), "{report}");
    assert_eq!(report["schema_version"], 1);
    assert_eq!(check(&report, "server_executable")?["status"], "pass");
    assert_eq!(check(&report, "configuration")?["status"], "pass");
    let name = check(&report, "machine_name")?;
    assert_eq!(name["status"], "fail", "{name}");
    assert!(text(&name["fix"]).starts_with("Run `mimux setup"), "{name}");
    let service = check(&report, "service")?;
    assert_eq!(service["status"], "fail", "{service}");
    assert_eq!(service["fix"], "Run `mimux setup`.");
    let server = check(&report, "server")?;
    assert_eq!(server["status"], "fail", "{server}");
    assert!(
        text(&server["fix"]).starts_with("Run `mimux up`"),
        "{server}"
    );
    for skipped in [
        "claude_code_hooks",
        "codex_mcp",
        "pwf_release",
        "gtl_release",
    ] {
        assert_eq!(check(&report, skipped)?["status"], "skip", "{report}");
    }

    let output = fixture.doctor_command(port, &["doctor"])?.output()?;
    assert_eq!(output.status.code(), Some(7));
    let printed = String::from_utf8(output.stdout)?;
    assert!(printed.contains("FAIL  Machine name\n"), "{printed}");
    assert!(
        printed.contains("      Fix: Run `mimux setup`.\n"),
        "{printed}"
    );
    Ok(())
}

#[test]
fn settings_the_servers_readers_refuse_fail_the_configuration() -> TestResult {
    let fixture = Fixture::new()?;
    fs::create_dir_all(fixture.config.parent().ok_or("config has no parent")?)?;
    fs::write(
        &fixture.config,
        "[remote]\nname = \"desk\"\nhosts = [3]\n\n[push]\nvapid_contact = 3\n",
    )?;

    let (code, report) = fixture.doctor(unused_port()?)?;

    assert_eq!(code, Some(7));
    let configuration = check(&report, "configuration")?;
    assert_eq!(configuration["status"], "fail", "{configuration}");
    let detail = text(&configuration["detail"]);
    assert!(detail.contains("`remote.hosts` in"), "{detail}");
    assert!(detail.contains("`push` in"), "{detail}");
    assert!(text(&configuration["fix"]).starts_with("Correct each setting above"));
    assert_eq!(check(&report, "machine_name")?["status"], "pass");
    Ok(())
}

#[test]
fn a_configuration_that_does_not_parse_still_gets_a_report() -> TestResult {
    let fixture = Fixture::new()?;
    fs::create_dir_all(fixture.config.parent().ok_or("config has no parent")?)?;
    fs::write(&fixture.config, "[remote\n")?;

    let (code, report) = fixture.doctor(unused_port()?)?;

    assert_eq!(code, Some(7));
    assert_eq!(check(&report, "configuration")?["status"], "fail");
    assert_eq!(check(&report, "machine_name")?["status"], "skip");
    assert_eq!(check(&report, "service")?["status"], "fail");
    Ok(())
}

#[test]
fn a_multiplexer_the_saved_lifecycle_needs_fails_when_it_does_not_run() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.migrate_database()?;
    fixture.set_terminal_shell_lifecycle("tmux")?;
    fixture.write_executable("tmux", "#!/bin/sh\nexit 64\n")?;

    let (_, report) = fixture.doctor(unused_port()?)?;

    let multiplexer = check(&report, "terminal_multiplexer")?;
    assert_eq!(multiplexer["status"], "fail", "{multiplexer}");
    assert!(
        text(&multiplexer["detail"]).contains("tmux -V"),
        "{multiplexer}"
    );
    assert!(
        text(&multiplexer["fix"]).starts_with("Install tmux"),
        "{multiplexer}"
    );
    Ok(())
}

#[test]
fn hooks_and_mcp_servers_agents_install_would_add_fail_until_it_adds_them() -> TestResult {
    let fixture = Fixture::new()?;
    let claude_home = fixture.directory.path().join("home/.claude");
    fs::create_dir_all(&claude_home)?;
    fs::write(claude_home.join("settings.json"), "{}\n")?;
    let port = unused_port()?;

    let (_, report) = fixture.doctor(port)?;
    for id in ["claude_code_hooks", "claude_code_mcp"] {
        let registration = check(&report, id)?;
        assert_eq!(registration["status"], "fail", "{registration}");
        assert!(
            text(&registration["fix"]).starts_with("Run `mimux agents install`"),
            "{registration}"
        );
    }
    assert_eq!(check(&report, "codex_hooks")?["status"], "skip");

    let installed = fixture
        .doctor_command(port, &["agents", "install"])?
        .output()?;
    assert!(installed.status.success(), "{}", stderr(&installed));
    let (_, report) = fixture.doctor(port)?;
    for id in ["claude_code_hooks", "claude_code_mcp"] {
        assert_eq!(check(&report, id)?["status"], "pass", "{report}");
    }
    Ok(())
}

#[test]
fn a_pwf_of_another_release_fails_and_a_gtl_of_the_hosted_one_passes() -> TestResult {
    let fixture = Fixture::new()?;
    let hosted = fixture.hosted_releases()?;
    fixture.write_executable("pwf", &module_cli("pwf", "0.0.0-other"))?;
    fixture.write_executable("gtl", &module_cli("git-tools", text(&hosted["gtl"])))?;

    let (code, report) = fixture.doctor(unused_port()?)?;

    assert_eq!(code, Some(7));
    let pwf = check(&report, "pwf_release")?;
    assert_eq!(pwf["status"], "fail", "{pwf}");
    assert!(
        text(&pwf["detail"]).contains("release 0.0.0-other"),
        "{pwf}"
    );
    assert!(
        text(&pwf["fix"]).contains("`just install cli pwf`"),
        "{pwf}"
    );
    assert_eq!(check(&report, "gtl_release")?["status"], "pass", "{report}");
    Ok(())
}

#[test]
fn a_tailnet_without_magic_dns_fails_with_where_to_turn_it_on() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.write_executable("tailscale", &tailscale_stand_in(false))?;

    let (_, report) = fixture.doctor(unused_port()?)?;

    let tailscale = check(&report, "tailscale")?;
    assert_eq!(tailscale["status"], "fail", "{tailscale}");
    assert!(
        text(&tailscale["fix"]).starts_with("Turn on MagicDNS"),
        "{tailscale}"
    );
    Ok(())
}

#[test]
fn a_udp_port_another_process_holds_fails_naming_it() -> TestResult {
    let fixture = Fixture::new()?;
    let holder = UdpSocket::bind("127.0.0.1:0")?;
    let port = holder.local_addr()?.port();

    let (_, report) = fixture.doctor(port)?;

    let udp = check(&report, "webtransport_udp")?;
    assert_eq!(udp["status"], "fail", "{udp}");
    assert!(
        text(&udp["detail"]).starts_with(&format!("process {} holds UDP port", std::process::id())),
        "{udp}"
    );
    Ok(())
}

#[test]
fn a_set_up_running_mimux_passes() -> TestResult {
    let fixture = Fixture::new()?;
    let service = fixture.run_service_units()?;
    let mimux = Path::new(env!("CARGO_BIN_EXE_mimux"));
    let port = unused_port()?;
    let set_up = fixture.run(
        mimux,
        &["--port", &port.to_string(), "setup", "--name", "desk"],
    )?;
    assert!(set_up.status.success(), "{}", stderr(&set_up));
    assert!(fixture.run(mimux, &["up"])?.status.success());
    super::service::wait_for_status(&fixture, &service, 0)?;
    let hosted = fixture.hosted_releases()?;
    fixture.write_executable("tailscale", &tailscale_stand_in(true))?;
    fixture.write_executable("pwf", &module_cli("pwf", text(&hosted["pwf"])))?;
    fixture.write_executable("gtl", &module_cli("git-tools", text(&hosted["gtl"])))?;

    let (code, report) = fixture.doctor(port)?;

    assert_eq!(code, Some(0), "{report}\nserver log:\n{}", service.log());
    for id in [
        "server",
        "webtransport_udp",
        "tailscale",
        "pwf_release",
        "gtl_release",
    ] {
        assert_eq!(check(&report, id)?["status"], "pass", "{report}");
    }
    assert!(fixture.run(mimux, &["down"])?.status.success());
    Ok(())
}

#[test]
fn connect_reports_what_doctor_finds_when_mimux_does_not_start() -> TestResult {
    let fixture = Fixture::new()?;
    fixture.write_executable("systemctl", SYSTEMCTL_FAILING_START)?;

    let output = fixture
        .doctor_command(unused_port()?, &["connect", "--no-open", "--name", "desk"])?
        .output()?;

    assert_eq!(output.status.code(), Some(5), "{}", stderr(&output));
    assert_eq!(output.stdout, b"");
    let reported = stderr(&output);
    assert!(reported.starts_with("mimux: "), "{reported}");
    assert!(
        reported.contains("Job for mimux.service failed."),
        "{reported}"
    );
    assert!(reported.contains("\n`mimux doctor` found:\n"), "{reported}");
    assert!(reported.contains("PASS  User service\n"), "{reported}");
    assert!(reported.contains("FAIL  Server\n"), "{reported}");
    Ok(())
}

#[test]
fn connect_reports_what_doctor_finds_when_another_process_holds_the_port() -> TestResult {
    let fixture = Fixture::new()?;
    let holder = TcpListener::bind("127.0.0.1:0")?;
    let port = holder.local_addr()?.port();

    let output = fixture
        .doctor_command(port, &["connect", "--no-open", "--name", "desk"])?
        .output()?;

    assert_eq!(output.status.code(), Some(4), "{}", stderr(&output));
    assert!(!output.stdout.is_empty(), "{}", stderr(&output));
    let reported = stderr(&output);
    assert!(
        reported.starts_with("\n`mimux doctor` found:\n"),
        "{reported}"
    );
    assert!(reported.contains("FAIL  Server\n"), "{reported}");
    Ok(())
}

#[test]
fn a_server_executable_missing_or_of_another_build_fails_and_connect_reports_it() -> TestResult {
    let fixture = Fixture::new()?;
    let port = unused_port()?;
    let without_server = fixture.isolated_runtime(None)?;

    let (code, report) =
        reported(fixture.isolated_command(&without_server, port, &["doctor", "--json"])?)?;

    assert_eq!(code, Some(7), "{report}");
    let server = check(&report, "server_executable")?;
    assert_eq!(server["status"], "fail", "{server}");
    assert!(
        text(&server["detail"]).ends_with("is not installed or executable"),
        "{server}"
    );

    let beside_another_build =
        fixture.isolated_runtime(Some("#!/bin/sh\nprintf 'mimux-server 0.0.0-other\\n'\n"))?;
    let output = fixture
        .isolated_command(
            &beside_another_build,
            port,
            &["connect", "--no-open", "--name", "desk"],
        )?
        .output()?;

    assert_eq!(output.status.code(), Some(5), "{}", stderr(&output));
    let reported = stderr(&output);
    assert!(reported.contains("does not match mimux"), "{reported}");
    assert!(reported.contains("\n`mimux doctor` found:\n"), "{reported}");
    assert!(reported.contains("FAIL  Server executable\n"), "{reported}");
    Ok(())
}

#[test]
fn connect_reports_what_doctor_finds_when_the_configuration_cannot_be_read() -> TestResult {
    let fixture = Fixture::new()?;
    fs::create_dir_all(fixture.config.parent().ok_or("config has no parent")?)?;
    fs::write(&fixture.config, "[server]\nport = 0\n")?;

    let output = fixture
        .doctor_command(unused_port()?, &["connect", "--no-open", "--name", "desk"])?
        .output()?;

    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    let reported = stderr(&output);
    assert!(reported.starts_with("mimux: "), "{reported}");
    assert!(reported.contains("\n`mimux doctor` found:\n"), "{reported}");
    assert!(reported.contains("FAIL  Configuration\n"), "{reported}");
    Ok(())
}
