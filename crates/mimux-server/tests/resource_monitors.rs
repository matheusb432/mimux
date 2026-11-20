#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, reason = "test setup and assertions")]

//! Drives resource monitors through a real server whose stub tmux names a pane running a real
//! process, across a restart.

use std::{
    path::Path,
    process::{Child, Command},
    time::Duration,
};

use mimux_wire::pb::{
    self, ErrorDetail, ErrorReason, ResourceMonitorState,
    resource_monitor_service_client::ResourceMonitorServiceClient,
};
use prost::Message as _;
use tonic::Code;

use crate::support;

const FIXTURE_RUNNER: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../mimux-infra/tests/fixtures/tmux"
);

/// A `sleep` the stub tmux names as session `work`'s pane, reaped on drop.
struct PaneProcess(Child);

impl Drop for PaneProcess {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn spawn_server(port: u16, root: &Path) -> Child {
    support::server_command(root, &[&root.join("bin")])
        .args([
            "--port",
            &port.to_string(),
            "--interface",
            "127.0.0.1",
            "--mux",
            "tmux",
        ])
        .args(support::WEBTRANSPORT_PORT_EPHEMERAL_ARGS)
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap()
}

/// A stub tmux that answers the monitor's layout query with this test process as the server
/// and `pane` as session `work`'s only pane, and every other query with nothing.
fn stub_tmux(root: &Path, pane: &PaneProcess) {
    let bin = root.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::os::unix::fs::symlink(FIXTURE_RUNNER, bin.join("tmux")).unwrap();
    std::fs::write(
        bin.join("tmux.fixture"),
        format!(
            "case \"$*\" in *list-clients*) printf 'pane\\t{}\\t{}\\twork\\nclient\\t1\\t0\\twork\\n' ;; esac\n",
            std::process::id(),
            pane.0.id()
        ),
    )
    .unwrap();
}

async fn client(port: u16) -> ResourceMonitorServiceClient<support::Channel> {
    ResourceMonitorServiceClient::new(support::connect(port).await)
}

fn reason(status: &tonic::Status) -> ErrorReason {
    ErrorDetail::decode(status.details()).unwrap().reason()
}

async fn monitor(port: u16, id: &str) -> pb::ResourceMonitor {
    client(port)
        .await
        .get_resource_monitor(pb::GetResourceMonitorRequest {
            monitor_id: id.to_owned(),
        })
        .await
        .unwrap()
        .into_inner()
        .monitor
        .unwrap()
}

/// Waits for the recording to hold at least `samples` samples.
async fn sampled(port: u16, id: &str, samples: u32) -> pb::ResourceMonitor {
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let monitor = monitor(port, id).await;
            if monitor.sample_count >= samples {
                return monitor;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap()
}

async fn start(port: u16, label: &str) -> Result<String, tonic::Status> {
    client(port)
        .await
        .start_resource_monitor(pb::StartResourceMonitorRequest {
            duration_seconds: 60,
            interval_seconds: Some(5),
            label: Some(label.to_owned()),
        })
        .await
        .map(|response| response.into_inner().monitor_id)
}

#[tokio::test]
async fn recordings_sample_report_resume_after_a_restart_and_stop() {
    let root = tempfile::tempdir().unwrap();
    let pane = PaneProcess(Command::new("sleep").arg("600").spawn().unwrap());
    stub_tmux(root.path(), &pane);
    support::migrate_data_home(&root.path().join("xdg-data"));
    let mut server = support::spawn_on_free_port(|port| spawn_server(port, root.path()));
    let port = server.port();

    let id = start(port, "first").await.unwrap();
    let running = sampled(port, &id, 1).await;
    assert_eq!(running.state(), ResourceMonitorState::Running);
    assert_eq!(running.label.as_deref(), Some("first"));
    assert_eq!(running.interval_seconds, 5);

    let report = client(port)
        .await
        .get_resource_monitor_report(pb::GetResourceMonitorReportRequest {
            monitor_id: id.clone(),
            top_count: None,
        })
        .await
        .unwrap()
        .into_inner();
    let summary = report.report.unwrap();
    assert_eq!(summary.sessions[0].name, "work");
    let multiplexer_server = summary.multiplexer_server.unwrap();
    assert_eq!(
        (multiplexer_server.multiplexer(), multiplexer_server.pid),
        (pb::TerminalMultiplexer::Tmux, std::process::id())
    );
    assert!(
        report
            .text
            .contains(&format!("tmux server: pid {}", std::process::id())),
        "{}",
        report.text
    );
    assert!(report.text.contains("\n- work: "), "{}", report.text);
    assert!(report.text.contains("\nmimux-server: "), "{}", report.text);

    server.stop();
    let server = server.restart(|port| spawn_server(port, root.path()));
    let resumed = sampled(port, &id, running.sample_count + 1).await;
    assert_eq!(resumed.state(), ResourceMonitorState::Running);

    client(port)
        .await
        .stop_resource_monitor(pb::StopResourceMonitorRequest {
            monitor_id: id.clone(),
        })
        .await
        .unwrap();
    let stopped = monitor(port, &id).await;
    assert_eq!(stopped.state(), ResourceMonitorState::Stopped);
    assert!(stopped.ended_at_unix_micros.is_some());
    let again = client(port)
        .await
        .stop_resource_monitor(pb::StopResourceMonitorRequest {
            monitor_id: id.clone(),
        })
        .await
        .unwrap_err();
    assert_eq!(again.code(), Code::FailedPrecondition);
    assert_eq!(reason(&again), ErrorReason::ResourceMonitorNotRunning);

    let listed = client(port)
        .await
        .list_resource_monitors(pb::ListResourceMonitorsRequest {})
        .await
        .unwrap()
        .into_inner()
        .monitors;
    assert_eq!(listed.len(), 1);
    drop(server);
}

#[tokio::test]
async fn starts_are_bounded_and_snapshots_need_no_recording() {
    let root = tempfile::tempdir().unwrap();
    let pane = PaneProcess(Command::new("sleep").arg("600").spawn().unwrap());
    stub_tmux(root.path(), &pane);
    support::migrate_data_home(&root.path().join("xdg-data"));
    let server = support::spawn_on_free_port(|port| spawn_server(port, root.path()));
    let port = server.port();

    let too_short = client(port)
        .await
        .start_resource_monitor(pb::StartResourceMonitorRequest {
            duration_seconds: 10,
            interval_seconds: None,
            label: None,
        })
        .await
        .unwrap_err();
    assert_eq!(too_short.code(), Code::InvalidArgument);
    for index in 0..4 {
        start(port, &format!("run {index}")).await.unwrap();
    }
    let exhausted = start(port, "one too many").await.unwrap_err();
    assert_eq!(exhausted.code(), Code::ResourceExhausted);
    assert_eq!(reason(&exhausted), ErrorReason::ResourceMonitorLimitReached);
    assert_eq!(
        exhausted.message(),
        "4 resource monitors are running, as many as the server allows; find them with `mimux \
         monitor list`, and stop one with `mimux monitor stop ID` to free a slot"
    );
    let unknown = client(port)
        .await
        .get_resource_monitor(pb::GetResourceMonitorRequest {
            monitor_id: "00000000".to_owned(),
        })
        .await
        .unwrap_err();
    assert_eq!(unknown.code(), Code::NotFound);
    assert_eq!(reason(&unknown), ErrorReason::ResourceMonitorNotFound);

    let snapshot = client(port)
        .await
        .get_resource_snapshot(pb::GetResourceSnapshotRequest { top_count: Some(1) })
        .await
        .unwrap()
        .into_inner();
    assert!(snapshot.snapshot.unwrap().system.unwrap().cpu_count > 0);
    assert!(snapshot.text.starts_with("snapshot: "), "{}", snapshot.text);
    assert!(snapshot.text.contains("\n- work: "), "{}", snapshot.text);
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "one server journey verifies traffic counted per client, stream, call and QUIC connection"
)]
async fn snapshots_count_each_client_stream_call_and_quic_traffic() {
    use pb::{call_traffic::Route, traffic_client::Client};

    let root = tempfile::tempdir().unwrap();
    let pane = PaneProcess(Command::new("sleep").arg("600").spawn().unwrap());
    stub_tmux(root.path(), &pane);
    support::migrate_data_home(&root.path().join("xdg-data"));
    let server = support::spawn_on_free_port(|port| spawn_server(port, root.path()));
    let port = server.port();

    let connection = support::stream_connection(port).await;
    let mut settings = connection
        .open(pb::stream_open::Request::SystemSettings(
            pb::WatchSystemSettingsRequest::default(),
        ))
        .await
        .unwrap();
    assert!(matches!(
        settings.message::<pb::WatchSystemSettingsResponse>().await,
        Ok(Some(_))
    ));
    let mut forwarded = tonic::Request::new(pb::ListResourceMonitorsRequest {});
    forwarded
        .metadata_mut()
        .insert("x-forwarded-for", "100.64.0.7".parse().unwrap());
    client(port)
        .await
        .list_resource_monitors(forwarded)
        .await
        .unwrap();
    let mut unpaired = tonic::Request::new(pb::ListResourceMonitorsRequest {});
    unpaired
        .metadata_mut()
        .insert("x-forwarded-for", "100.64.0.9".parse().unwrap());
    let unauthenticated =
        tonic::transport::Endpoint::from_shared(format!("http://127.0.0.1:{port}"))
            .unwrap()
            .connect()
            .await
            .unwrap();
    assert!(
        ResourceMonitorServiceClient::new(unauthenticated)
            .list_resource_monitors(unpaired)
            .await
            .is_err()
    );

    let response = client(port)
        .await
        .get_resource_snapshot(pb::GetResourceSnapshotRequest { top_count: None })
        .await
        .unwrap()
        .into_inner();
    let text = response.text;
    let traffic = response.snapshot.unwrap().traffic;
    let of = |wanted: &Client| {
        traffic.iter().find(|traffic| {
            traffic
                .client
                .as_ref()
                .and_then(|client| client.client.as_ref())
                == Some(wanted)
        })
    };
    let local = of(&Client::Local(true));
    assert!(local.is_some(), "{text}");
    let local = local.unwrap();
    let feed = local
        .streams
        .iter()
        .find(|stream| stream.kind() == pb::TrafficStreamKind::SystemSettings)
        .and_then(|stream| stream.bytes)
        .unwrap_or_default();
    assert!(feed.sent > 0 && feed.received > 0, "{text}");
    let quic = local.quic.unwrap();
    assert_eq!((quic.connections, local.sessions_open), (1, 1), "{text}");
    assert!(
        quic.datagrams_sent > 0 && quic.datagrams_received > 0,
        "{text}"
    );
    assert!(quic.bytes.unwrap().sent > feed.sent, "{text}");
    let bootstrap = local
        .calls
        .iter()
        .find(|call| {
            call.route
                == Some(Route::GrpcMethod(
                    "/mimux.v1.ConnectionService/OpenStreamConnection".to_owned(),
                ))
        })
        .cloned()
        .unwrap_or_default();
    assert_eq!(bootstrap.calls, 1, "{text}");
    assert!(bootstrap.bytes.unwrap_or_default().sent > 0, "{text}");
    let phone = of(&Client::Address("100.64.0.7".to_owned()));
    assert!(phone.is_some(), "{text}");
    let phone = phone.unwrap();
    assert_eq!(phone.calls.len(), 1, "{text}");
    assert_eq!(
        phone.calls[0].route,
        Some(Route::GrpcMethod(
            "/mimux.v1.ResourceMonitorService/ListResourceMonitors".to_owned()
        )),
        "{text}"
    );
    assert!(
        text.contains(
            "\ntraffic since the server started, sent to each client and received from it:\n"
        ),
        "{text}"
    );
    assert!(
        text.contains("\n  streams: system_settings sent "),
        "{text}"
    );
    assert!(text.contains("\n- 100.64.0.7: "), "{text}");
    let rejected = of(&Client::Address("100.64.0.9".to_owned()));
    assert_eq!(
        rejected.map(|rejected| rejected.calls.iter().map(|call| call.calls).sum::<u64>()),
        Some(1),
        "a request authentication rejected is not counted: {text}"
    );
    drop(connection);
}

#[tokio::test]
async fn a_server_finding_the_monitors_held_names_their_holder() {
    let root = tempfile::tempdir().unwrap();
    let monitors = root.path().join("xdg-state/mimux/monitors");
    std::fs::create_dir_all(&monitors).unwrap();
    let lock = std::fs::File::create(monitors.join(".lock")).unwrap();
    lock.try_lock().unwrap();
    std::fs::write(monitors.join(".lock"), "4242\n").unwrap();
    let pane = PaneProcess(Command::new("sleep").arg("600").spawn().unwrap());
    stub_tmux(root.path(), &pane);
    support::migrate_data_home(&root.path().join("xdg-data"));
    let server = support::spawn_on_free_port(|port| spawn_server(port, root.path()));

    let refused = start(server.port(), "held").await.unwrap_err();
    assert_eq!(refused.code(), Code::Unavailable);
    assert_eq!(reason(&refused), ErrorReason::ResourceMonitorUnavailable);
    assert_eq!(
        refused.message(),
        "another mimux-server (pid 4242) holds this server's resource monitor directory; use \
         that server, or stop it and restart this one"
    );
    drop(lock);
}

#[tokio::test]
async fn snapshots_on_herdr_core_report_its_core_holders_and_terminals() {
    use mimux_wire::pb::terminal_session_service_client::TerminalSessionServiceClient;

    use crate::terminal_endpoints::herdr_core::HerdrCoreFixture;

    let Some(fixture) = HerdrCoreFixture::new() else {
        return;
    };
    let server = support::spawn_on_free_port(|port| fixture.spawn_server(port));
    let port = server.port();
    TerminalSessionServiceClient::new(support::connect(port).await)
        .start_scratch_terminal_session(pb::StartScratchTerminalSessionRequest {
            name_base: "work".to_owned(),
            host: None,
            directory: None,
        })
        .await
        .unwrap();

    let snapshot = client(port)
        .await
        .get_resource_snapshot(pb::GetResourceSnapshotRequest { top_count: None })
        .await
        .unwrap()
        .into_inner();

    let text = snapshot.text;
    let snapshot = snapshot.snapshot.unwrap();
    let server_usage = snapshot.multiplexer_server.unwrap();
    assert_eq!(
        server_usage.multiplexer(),
        pb::TerminalMultiplexer::HerdrCore,
        "{text}"
    );
    assert_eq!(server_usage.clients, None);
    assert_eq!(server_usage.holders.unwrap().processes, 1, "{text}");
    let work = snapshot
        .sessions
        .iter()
        .find(|session| session.name == "work")
        .unwrap();
    assert_eq!((work.panes, work.clients), (1, None), "{text}");
    assert!(work.processes >= 1, "{text}");
    assert!(
        text.contains(&format!("\nherdr-core server: pid {}, ", server_usage.pid)),
        "{text}"
    );
    assert!(text.contains("\nherdr-core holders: "), "{text}");
}
