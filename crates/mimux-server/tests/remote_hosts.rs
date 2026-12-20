#![cfg(unix)]
#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

//! Drives sessions on configured SSH hosts through a real server with a stubbed `ssh`.

use std::{os::unix::fs::PermissionsExt as _, path::Path, process::Child, time::Duration};

use futures_util::StreamExt as _;
use mimux_models::{HostSession, RemoteHost, SessionName};
use mimux_wire::{
    pb::{
        self, ListTerminalSessionsRequest, OpenProfileTerminalTabRequest,
        profile_service_client::ProfileServiceClient,
        profile_terminal_tab_service_client::ProfileTerminalTabServiceClient,
        project_service_client::ProjectServiceClient,
        terminal_session_service_client::TerminalSessionServiceClient,
    },
    terminal::{
        TerminalData, TerminalDimensions, TerminalHello, TerminalReconnectPolicy,
        TerminalServerFrame, TerminalStreamState, TerminalTarget, TerminalVisibility,
        decode_terminal_hello, decode_terminal_server_frame, encode_terminal_hello,
        encode_terminal_server_frame,
    },
};
use prost::Message as _;
use support::Channel;

use crate::support;

mod forwarding;
mod listings;
mod returning;
mod sessions;
mod unavailable;
mod unavailable_work;

/// Answers `tailscale status --json` with `tailscale-status.json` beside it, and as a box whose
/// tailscaled does not run without it. It answers `tailscale ping`, which it records in
/// `tailscale-pings`, with a reply while `tailscale-ping` beside it says `pong`, with none while
/// it says `silent`, and as a box whose tailscaled does not run otherwise.
const FAKE_TAILSCALE: &str = r#"#!/bin/sh
status="$(dirname "$0")/tailscale-status.json"
if [ "$1" = ping ]; then
  printf '%s\n' "$*" >> "$(dirname "$0")/tailscale-pings"
  for argument in "$@"; do address="$argument"; done
  case "$(cat "$(dirname "$0")/tailscale-ping" 2>/dev/null)" in
    pong) echo "pong from notebook-node ($address) via DERP(test) in 40ms"; exit 0 ;;
    silent) echo "ping \"$address\" timed out"; echo 'no reply' >&2; exit 1 ;;
    *) echo 'failed to connect to local tailscaled' >&2; exit 1 ;;
  esac
fi
[ "$*" = 'status --json' ] || exit 64
if test -f "$status"; then cat "$status"; else echo 'failed to connect to local tailscaled' >&2; exit 1; fi
"#;

/// Answers as `notebook`'s Mimux does. It lists the sessions in `sessions` beside it, each with one
/// pane in pane scans, which it counts in `sessions.scans`, once for each `ssh` that asks, which it
/// counts in `sessions.logins`, or, while `sessions.repeats` exists, once for each line of that
/// `ssh`'s input, as a Mimux that repeats its listing does. It records sessions created or deleted
/// through it there, stores uploads it receives in `uploaded` beside it, and answers a terminal
/// relay with the frames in `relay-frames`, keeping the relay's input in `relay-input-<pid>`. While
/// `sessions.offline` exists, listings, relays, creations, scratch starts, deletions, uploads, and
/// forwarded requests fail as `ssh` does with its text when the host does not answer; each relay
/// attempt is counted in `sessions.relay-attempts`, and each other attempt but a listing is named
/// in `sessions.command-attempts`. A relay that starts while `sessions.vanishes` exists fails once
/// `sessions.vanished` appears, with its text, as `ssh` does when the host stops answering. A
/// forwarded request is kept in `forwarded-<method>` beside it and answered with
/// `reply-<method>`. Its activity stream fails as a stopped server's does. Its configuration names
/// `notebook` the machine `notebook-node`.
const FAKE_SSH: &str = r#"#!/bin/sh
if [ "$1" = -G ]; then printf 'user lab-user\nhostname notebook-node\n'; exit 0; fi
state="$(dirname "$0")/sessions"
for argument in "$@"; do remote="$argument"; done
unreached() {
  if test -f "$state.offline"; then
    printf '%s\n' "$1" >> "$state.command-attempts"; cat "$state.offline" >&2; exit 255
  fi
}
case "$remote" in
  *"'mimux' 'project' 'upload'"*)
    unreached upload
    eval "set -- $remote"
    [ "$5 $7" = "- --json" ] || exit 64
    cat > "$(dirname "$0")/uploaded"
    printf '{\n  "path": "/srv/%s/.mimux/uploaded/%s",\n  "size_bytes": 0\n}\n' "$4" "${6#--name=}" ;;
  *"'mimux' 'forward'"*)
    unreached forward
    eval "set -- $remote"
    cat > "$(dirname "$0")/forwarded-$3"
    cat "$(dirname "$0")/reply-$3" ;;
  *"'mimux' 'terminal' 'list' '--json'"*)
    if test -f "$state.offline"; then cat "$state.offline" >&2; exit 255; fi
    awk 'BEGIN { printf "[" } { printf "%s\"%s\"", (NR > 1 ? "," : ""), $0 } END { printf "]" }' "$state" ;;
  *"'mimux' 'terminal' 'panes' '--json'"*)
    list_panes() {
      printf 'scan\n' >> "$state.scans"
      if test -f "$state.offline"; then cat "$state.offline" >&2; exit 255; fi
      listed="$state"
      awk 'BEGIN { printf "[" }
        { printf "%s{\"session_name\":\"%s\",\"panes\":[{\"pane_id\":\"%%%d\",\"active\":true,\"foreground_command\":\"zsh\",\"title\":null}]}",
            (NR > 1 ? "," : ""), $0, NR }
        END { printf "]\n" }' "$listed"
    }
    printf 'login\n' >> "$state.logins"
    if test -f "$state.repeats"; then while read -r request; do list_panes; done; else list_panes; fi ;;
  *"'mimux' 'terminal' 'activity' 'watch'"*) echo 'mimux: the server is not running' >&2; exit 5 ;;
  *"'mimux' 'project' 'sessions'"*)
    unreached create; eval "set -- $remote"; printf '%s\n' "$5" >> "$state" ;;
  *"'mimux' 'terminal' 'scratch'"*)
    unreached scratch
    eval "set -- $remote"
    [ "$5" = --dir ] && printf '%s\n' "$6" >> "$state.scratch-directories"
    name="$4"
    while grep -qx "$name" "$state"; do name="$name-x"; done
    printf '%s\n' "$name" >> "$state"
    printf '%s\n' "$name" ;;
  *"'mimux' 'terminal' 'delete'"*)
    unreached delete
    eval "set -- $remote"
    grep -qx "$4" "$state" || exit 6
    grep -vx "$4" "$state" > "$state.next"; mv "$state.next" "$state" ;;
  *"'mimux' 'terminal' 'relay'"*)
    if test -f "$state.offline"; then
      printf 'relay\n' >> "$state.relay-attempts"; cat "$state.offline" >&2; exit 255
    fi
    # A background command reads /dev/null unless given another descriptor of the input; it leaves
    # the error output, which ends when `ssh` exits.
    exec 3<&0
    cat <&3 > "$(dirname "$0")/relay-input-$$" 2> /dev/null &
    test -f "$state.vanishes" || exec tail -c +1 -f "$(dirname "$0")/relay-frames"
    tail -c +1 -f "$(dirname "$0")/relay-frames" &
    frames=$!
    while ! test -f "$state.vanished"; do sleep 0.05; done
    kill "$frames"; cat "$state.vanished" >&2; exit 255 ;;
  *) printf 'unexpected ssh command: %s\n' "$remote" >&2; exit 64 ;;
esac
"#;

struct RemoteFixture {
    _cwd: tempfile::TempDir,
    sessions: std::path::PathBuf,
    server: support::ServerProcess,
    channel: Channel,
    profile_id: i64,
}

/// Starts the server, reaching logind on `system_bus` when given.
fn spawn_server(
    port: u16,
    cwd: &Path,
    executables: &Path,
    timers: support::RemoteHostTimerDivisor,
    system_bus: Option<&str>,
) -> Child {
    support::migrate_data_home(&cwd.join("xdg-data"));
    let mut command = support::server_command(cwd, &[executables]);
    if let Some(system_bus) = system_bus {
        command.env("DBUS_SYSTEM_BUS_ADDRESS", system_bus);
    }
    command
        .args([
            "--port",
            &port.to_string(),
            "--interface",
            "127.0.0.1",
            "--mux",
            "tmux",
        ])
        .args(support::WEBTRANSPORT_PORT_EPHEMERAL_ARGS)
        .args(timers.server_args())
        .env("MIMUX_CONFIG", cwd.join("config.toml"))
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap()
}

async fn remote_fixture(running: &[&str]) -> RemoteFixture {
    remote_fixture_with_connection(running, false, support::RemoteHostTimerDivisor::WHOLE).await
}

async fn remote_fixture_with_connection(
    running: &[&str],
    offline: bool,
    timers: support::RemoteHostTimerDivisor,
) -> RemoteFixture {
    remote_fixture_with_tailnet(
        running,
        offline.then_some("host unreachable\n"),
        timers,
        None,
    )
    .await
}

/// A fixture whose `tailscale` reports `tailnet_status` from the server's start, or fails
/// without one, and whose host fails as `ssh` says in `offline` from the server's start.
async fn remote_fixture_with_tailnet(
    running: &[&str],
    offline: Option<&str>,
    timers: support::RemoteHostTimerDivisor,
    tailnet_status: Option<&str>,
) -> RemoteFixture {
    remote_fixture_on_system_bus(running, offline, timers, tailnet_status, None).await
}

/// The fixture [`remote_fixture_with_tailnet`] builds, whose server reaches logind on
/// `system_bus` when given.
async fn remote_fixture_on_system_bus(
    running: &[&str],
    offline: Option<&str>,
    timers: support::RemoteHostTimerDivisor,
    tailnet_status: Option<&str>,
    system_bus: Option<&str>,
) -> RemoteFixture {
    let cwd = tempfile::tempdir().unwrap();
    let executables = cwd.path().join("bin");
    std::fs::create_dir(&executables).unwrap();
    let ssh = executables.join("ssh");
    std::fs::write(&ssh, FAKE_SSH).unwrap();
    std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755)).unwrap();
    let tailscale = executables.join("tailscale");
    std::fs::write(&tailscale, FAKE_TAILSCALE).unwrap();
    std::fs::set_permissions(&tailscale, std::fs::Permissions::from_mode(0o755)).unwrap();
    if let Some(status) = tailnet_status {
        std::fs::write(executables.join("tailscale-status.json"), status).unwrap();
    }
    std::os::unix::fs::symlink("/usr/bin/true", executables.join("tmux")).unwrap();
    write_relay_frames(&executables);
    let sessions = executables.join("sessions");
    std::fs::write(
        &sessions,
        running.iter().fold(String::new(), |mut lines, name| {
            lines.push_str(name);
            lines.push('\n');
            lines
        }),
    )
    .unwrap();
    if let Some(offline) = offline {
        std::fs::write(sessions.with_extension("offline"), offline).unwrap();
    }
    std::fs::write(
        cwd.path().join("config.toml"),
        "[remote]\nname = \"test-host\"\nhosts = [\"notebook\"]\n",
    )
    .unwrap();
    let project_directory = cwd.path().join("alpha");
    std::fs::create_dir(&project_directory).unwrap();

    let server = support::spawn_on_free_port(|port| {
        spawn_server(port, cwd.path(), &executables, timers, system_bus)
    });
    let channel = support::connect(server.port()).await;
    ProjectServiceClient::new(channel.clone())
        .create_project(support::create_project_request(&support::new_project(
            "ALP",
            "Alpha",
            &project_directory,
            "alpha",
        )))
        .await
        .unwrap();
    let mut profiles = ProfileServiceClient::new(channel.clone());
    let profile_id = profiles
        .create_profile(pb::CreateProfileRequest {
            profile_name: "work".to_owned(),
        })
        .await
        .unwrap()
        .into_inner()
        .profile_id;
    profiles
        .add_profile_projects(pb::AddProfileProjectsRequest {
            profile_id,
            project_ids: vec!["ALP".to_owned()],
        })
        .await
        .unwrap();
    RemoteFixture {
        _cwd: cwd,
        sessions,
        server,
        channel,
        profile_id,
    }
}

impl RemoteFixture {
    // The catalog reads the saved listing. Listing sessions would request another scan.
    async fn catalog_host(&self) -> pb::RemoteHostSessions {
        TerminalSessionServiceClient::new(self.channel.clone())
            .get_terminal_catalog(pb::GetTerminalCatalogRequest {
                profile_id: self.profile_id,
            })
            .await
            .unwrap()
            .into_inner()
            .remote_hosts
            .remove(0)
    }

    async fn listed_sessions(&self) -> Option<Vec<String>> {
        let response = TerminalSessionServiceClient::new(self.channel.clone())
            .list_terminal_sessions(ListTerminalSessionsRequest {})
            .await
            .unwrap()
            .into_inner();
        assert_eq!(response.remote_hosts.len(), 1, "{response:?}");
        let host = &response.remote_hosts[0];
        assert_eq!(host.host, "notebook");
        match &host.listing {
            Some(pb::remote_host_sessions::Listing::Running(running)) => {
                Some(running.session_names.clone())
            }
            _ => None,
        }
    }

    /// Waits for a listing that names exactly `expected`.
    async fn wait_for_listing(&self, expected: &[&str]) {
        TerminalSessionServiceClient::new(self.channel.clone())
            .refresh_remote_hosts(pb::RefreshRemoteHostsRequest {})
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(15), async {
            while self.listed_sessions().await.is_none_or(|listed| {
                listed
                    .iter()
                    .map(String::as_str)
                    .ne(expected.iter().copied())
            }) {
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        })
        .await
        .unwrap();
    }

    async fn open_tab(&self, host: Option<&str>, session: &str) -> Result<(), tonic::Status> {
        ProfileTerminalTabServiceClient::new(self.channel.clone())
            .open_profile_terminal_tab(OpenProfileTerminalTabRequest {
                profile_id: self.profile_id,
                session_name: session.to_owned(),
                host: host.map(str::to_owned),
                insert_after: None,
            })
            .await
            .map(|_| ())
    }

    /// Attaches the host's `session` and reads until the host's relay reports the attachment.
    async fn attach(&self, session: &str) -> support::streaming::TerminalClientStream {
        let mut terminal = open_remote_terminal(self.server.port(), session).await;
        let mut output = String::new();
        tokio::time::timeout(Duration::from_secs(10), async {
            while !output.contains("REMOTE_ATTACHED") {
                let frame = decode_terminal_server_frame(terminal.next().await.unwrap().unwrap());
                output.push_str(&frame_output(frame.unwrap()));
            }
        })
        .await
        .unwrap();
        // The relay answers before its input copy lands, so the hello it sent arrives later.
        let own = TerminalTarget::Named(HostSession::local(
            SessionName::try_new(session.to_owned()).unwrap(),
        ));
        let shown = tokio::time::timeout(Duration::from_secs(10), async {
            while !self.relay_hellos().iter().any(|hello| hello.target == own) {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await;
        assert!(shown.is_ok(), "the host's relay shows its own {session}");
        terminal
    }

    /// The hello each relay sent the host's Mimux.
    fn relay_hellos(&self) -> Vec<TerminalHello> {
        let directory = self.sessions.parent().unwrap();
        std::fs::read_dir(directory)
            .unwrap()
            .filter_map(|entry| {
                let entry = entry.unwrap();
                let name = entry.file_name();
                name.to_str()?
                    .starts_with("relay-input-")
                    .then(|| entry.path())
            })
            .filter_map(|path| {
                let input = std::fs::read(path).unwrap();
                let (length, rest) = input.split_first_chunk::<4>()?;
                let hello = rest.get(..u32::from_be_bytes(*length) as usize)?;
                Some(
                    decode_terminal_hello(pb::TerminalClientHello::decode(hello).unwrap()).unwrap(),
                )
            })
            .collect()
    }

    async fn watch_tabs(&self) -> support::streaming::ClientStream {
        support::open_stream(
            self.server.port(),
            pb::stream_open::Request::ProfileTabs(pb::WatchProfileTerminalTabsRequest {
                held_fingerprint: None,
                profile_id: self.profile_id,
            }),
        )
        .await
    }
}

async fn next_tabs(stream: &mut support::streaming::ClientStream) -> Vec<String> {
    let bytes = tokio::time::timeout(Duration::from_secs(15), stream.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    pb::WatchProfileTerminalTabsResponse::decode(bytes)
        .unwrap()
        .tabs
        .unwrap()
        .tabs
        .into_iter()
        .map(|tab| match tab.host {
            Some(host) => format!("{host}: {}", tab.session_name),
            None => tab.session_name,
        })
        .collect()
}

/// Writes the frames the host's relay answers with to `relay-frames` in `directory`: its hello,
/// then output naming the attachment.
pub(crate) fn write_relay_frames(directory: &Path) {
    let mut frames = Vec::new();
    for frame in [
        TerminalServerFrame::Hello {
            reconnect_policy: TerminalReconnectPolicy::Automatic,
            stream_state: TerminalStreamState::Fresh,
            multiplexer: None,
        },
        TerminalServerFrame::Output(TerminalData::try_new(&b"REMOTE_ATTACHED\r\n"[..]).unwrap()),
    ] {
        let frame = encode_terminal_server_frame(&frame);
        frames.extend(u32::try_from(frame.len()).unwrap().to_be_bytes());
        frames.extend(frame);
    }
    std::fs::write(directory.join("relay-frames"), frames).unwrap();
}

fn frame_output(frame: TerminalServerFrame) -> String {
    match frame {
        TerminalServerFrame::Output(data) => String::from_utf8_lossy(data.as_bytes()).into_owned(),
        _ => String::new(),
    }
}

fn remote(name: &str) -> HostSession {
    HostSession::remote(
        RemoteHost::try_new("notebook".to_owned()).unwrap(),
        SessionName::try_new(name.to_owned()).unwrap(),
    )
}

async fn open_remote_terminal(
    port: u16,
    session: &str,
) -> support::streaming::TerminalClientStream {
    support::streaming::TerminalClientStream::new(
        support::open_stream(
            port,
            pb::stream_open::Request::Terminal(encode_terminal_hello(&TerminalHello {
                phone: false,
                resize_notifications: false,
                held_recent_files: None,
                target: TerminalTarget::Named(remote(session)),
                dimensions: TerminalDimensions::try_new(100, 30).unwrap(),
                visibility: TerminalVisibility::Hidden,
                output_cadence: None,
            })),
        )
        .await,
    )
}
