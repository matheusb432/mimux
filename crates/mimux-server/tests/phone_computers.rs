#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

//! Runs `mimux-dev phone-computers` with stand-ins for `ssh` and `tailscale`, and reads the list
//! it writes as the Android app does.

use std::{
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
};

use mimux_models::{
    connections::HttpsConnectionOrigin,
    phone_computer_list::{PhoneComputerKind, PhoneComputerList, ProbeAddress},
};
use mimux_wire::phone_computer_list::{phone_computer_list_from_toml, phone_computer_list_to_toml};
use qrcode::render::unicode::Dense1x2;

use crate::support;

/// Resolves `desk` to the tailnet name `desk` and every other host to `<host>.test`.
const FAKE_SSH: &str = r#"#!/bin/sh
[ "$1" = -G ] || exit 255
[ "$2" = -- ] && shift
case "$2" in
  desk) echo "hostname desk" ;;
  *) echo "hostname $2.test" ;;
esac
"#;

/// A tailnet holding this box and `desk`, each at a `MagicDNS` name.
const FAKE_TAILSCALE: &str = r#"#!/bin/sh
cat <<'EOF'
{"BackendState": "Running",
 "Self": {"HostName": "test-host", "DNSName": "test-host.example.ts.net.",
   "TailscaleIPs": ["100.64.0.5"], "Online": true},
 "Peer": {"nodekey:aa": {"HostName": "desk", "DNSName": "desk.example.ts.net.",
   "TailscaleIPs": ["100.64.0.9"], "Online": true}}}
EOF
"#;

/// A `tailscale` that cannot reach its daemon.
const UNREADABLE_TAILSCALE: &str =
    "#!/bin/sh\necho 'failed to connect to local tailscaled' >&2\nexit 1\n";

const CONFIGURATION: &str = r#"[remote]
name = "test-host"
hosts = ["desk", "notebook", "server"]
wake = { test-host = { mac = "02:00:00:00:00:05", home_gateway_mac = "02:00:00:00:00:01" }, desk = { mac = "02:00:00:00:00:0a", home_gateway_mac = "02:00:00:00:00:01" }, notebook = { mac = "02:00:00:00:00:0b", home_gateway_mac = "02:00:00:00:00:01" } }
"#;

/// The phone's list before the write: notebook as a laptop at an old address, server, which the
/// configuration lists without a wake target, and a computer the configuration does not name.
const PRESENT: &str = r#"
[[computers]]
name = "notebook"
kind = "laptop"
mac = "02:00:00:00:00:0f"
home_gateway_mac = "02:00:00:00:00:01"
addresses = ["192.168.1.99"]

[[computers]]
name = "server"
mac = "02:00:00:00:00:0d"
home_gateway_mac = "02:00:00:00:00:01"
addresses = ["server"]

[[computers]]
name = "attic"
mac = "02:00:00:00:00:0c"
home_gateway_mac = "02:00:00:00:00:01"
addresses = ["attic"]
"#;

struct PhoneComputersFixture {
    _directory: tempfile::TempDir,
    root: PathBuf,
    executables: PathBuf,
}

struct Written {
    list: PhoneComputerList,
    report: String,
}

impl PhoneComputersFixture {
    fn new() -> Self {
        Self::with_tailscale(FAKE_TAILSCALE)
    }

    /// The fixture whose `tailscale` runs `tailscale_script`.
    fn with_tailscale(tailscale_script: &str) -> Self {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path().to_path_buf();
        let executables = root.join("bin");
        std::fs::create_dir_all(&executables).unwrap();
        for (name, script) in [("ssh", FAKE_SSH), ("tailscale", tailscale_script)] {
            let path = executables.join(name);
            std::fs::write(&path, script).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let configuration = root.join("xdg-config/mimux/config.toml");
        std::fs::create_dir_all(configuration.parent().unwrap()).unwrap();
        std::fs::write(&configuration, CONFIGURATION).unwrap();
        let state = root.join("xdg-state/mimux");
        std::fs::create_dir_all(&state).unwrap();
        std::fs::write(
            state.join("remote-host-home-addresses.json"),
            r#"{"desk": "192.168.1.10"}"#,
        )
        .unwrap();
        Self {
            _directory: directory,
            root,
            executables,
        }
    }

    /// Writes the list over `present`, or onto a phone without one.
    fn write(&self, present: Option<&str>) -> Written {
        let output = self.root.join("computers.toml");
        let mut command = support::server_command(&self.root, &[self.executables.as_path()]);
        command.arg("phone-computers").arg("--output").arg(&output);
        if let Some(present) = present {
            let path = self.root.join("present.toml");
            std::fs::write(&path, present).unwrap();
            command.arg("--present").arg(path);
        }
        let run = command.output().unwrap();
        let report = String::from_utf8_lossy(&run.stdout).into_owned();
        assert!(
            run.status.success(),
            "{report}{}",
            String::from_utf8_lossy(&run.stderr)
        );
        Written {
            list: phone_computer_list_from_toml(
                &std::fs::read_to_string(Path::new(&output)).unwrap(),
            )
            .unwrap(),
            report,
        }
    }
}

fn names(list: &PhoneComputerList) -> Vec<&str> {
    list.computers()
        .iter()
        .map(|computer| computer.name.as_str())
        .collect()
}

fn page_origins(list: &PhoneComputerList) -> Option<Vec<&str>> {
    Some(
        list.page_origins()?
            .iter()
            .map(HttpsConnectionOrigin::as_str)
            .collect(),
    )
}

fn addresses(list: &PhoneComputerList, position: usize) -> Vec<&str> {
    list.computers()[position]
        .addresses
        .as_slice()
        .iter()
        .map(ProbeAddress::as_str)
        .collect()
}

#[test]
fn qr_encodes_the_same_computers_and_page_origins_as_a_fresh_install() {
    let fixture = PhoneComputersFixture::new();
    let list = fixture.write(None).list;
    let code = qrcode::QrCode::new(phone_computer_list_to_toml(&list).unwrap())
        .unwrap()
        .render::<Dense1x2>()
        .dark_color(Dense1x2::Light)
        .light_color(Dense1x2::Dark)
        .build();
    let output = support::server_command(&fixture.root, &[fixture.executables.as_path()])
        .args(["phone-computers", "--qr"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains(&code));
}

#[test]
fn qr_refuses_a_configuration_with_no_wake_targets() {
    let fixture = PhoneComputersFixture::new();
    std::fs::write(
        fixture.root.join("xdg-config/mimux/config.toml"),
        "[remote]\nname = \"test-host\"\n",
    )
    .unwrap();
    let output = support::server_command(&fixture.root, &[fixture.executables.as_path()])
        .args(["phone-computers", "--qr"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("No computers to import"));
}

#[test]
fn the_list_holds_this_box_and_each_host_with_a_wake_target_and_nothing_else() {
    let fixture = PhoneComputersFixture::new();

    let written = fixture.write(Some(PRESENT));

    assert_eq!(names(&written.list), ["test-host", "desk", "notebook"]);
    assert_eq!(addresses(&written.list, 0), ["100.64.0.5"]);
    assert_eq!(addresses(&written.list, 1), ["192.168.1.10", "100.64.0.9"]);
    assert_eq!(addresses(&written.list, 2), ["notebook.test"]);
    let notebook = &written.list.computers()[2];
    assert_eq!(
        notebook.kind,
        PhoneComputerKind::Laptop,
        "the phone's kind stays"
    );
    assert_eq!(notebook.wake.mac.to_string(), "02:00:00:00:00:0b");
    let report = &written.report;
    assert!(report.contains("server stays off the list"), "{report}");
    assert!(
        report.contains("computers on the list: test-host, desk, notebook"),
        "{report}"
    );
}

#[test]
fn the_list_names_the_pages_tailscale_serves_on_this_box_and_its_hosts_on_the_tailnet() {
    let fixture = PhoneComputersFixture::new();

    let written = fixture.write(Some(&format!(
        "page_origins = [\"https://old.example.ts.net\"]\n{PRESENT}"
    )));

    assert_eq!(
        page_origins(&written.list),
        Some(vec![
            "https://test-host.example.ts.net",
            "https://desk.example.ts.net"
        ])
    );
    assert!(
        written.report.contains(
            "pages the wake relay admits, from Tailscale's names: https://test-host.example.ts.net, https://desk.example.ts.net"
        ),
        "{}",
        written.report
    );
}

#[test]
fn the_configured_proxy_reaches_the_relay_list_with_or_without_tailscale() {
    let origin = "https://desk.example.test:8443";
    for (script, expected) in [
        (UNREADABLE_TAILSCALE, vec![origin]),
        (
            FAKE_TAILSCALE,
            vec![
                origin,
                "https://test-host.example.ts.net",
                "https://desk.example.ts.net",
            ],
        ),
    ] {
        let fixture = PhoneComputersFixture::with_tailscale(script);
        std::fs::write(
            fixture.root.join("xdg-config/mimux/config.toml"),
            format!("{CONFIGURATION}\n[server]\nproxy_origin = '{origin}'\n"),
        )
        .unwrap();
        assert_eq!(page_origins(&fixture.write(None).list), Some(expected));
    }
}

#[test]
fn while_tailscale_is_unreadable_the_list_keeps_the_pages_the_phone_had() {
    let fixture = PhoneComputersFixture::with_tailscale(UNREADABLE_TAILSCALE);

    let kept = fixture.write(Some(&format!(
        "page_origins = [\"https://desk.example.ts.net\"]\n{PRESENT}"
    )));
    let fresh = fixture.write(None);

    assert_eq!(
        page_origins(&kept.list),
        Some(vec!["https://desk.example.ts.net"])
    );
    assert!(
        kept.report.contains("kept from the phone's list"),
        "{}",
        kept.report
    );
    assert_eq!(page_origins(&fresh.list), None);
    assert!(
        fresh.report.contains("the list names no pages"),
        "{}",
        fresh.report
    );
}

#[test]
fn without_a_usable_list_on_the_phone_each_computer_is_a_desktop() {
    let fixture = PhoneComputersFixture::new();

    let replaced = fixture.write(Some("[[computers]]\nname = \"attic\"\n"));
    assert_eq!(names(&replaced.list), ["test-host", "desk", "notebook"]);
    assert!(
        replaced.report.contains("the phone's list is unusable"),
        "{}",
        replaced.report
    );

    let fresh = fixture.write(None);
    assert_eq!(names(&fresh.list), ["test-host", "desk", "notebook"]);
    assert_eq!(fresh.list.computers()[2].kind, PhoneComputerKind::Desktop);
}
