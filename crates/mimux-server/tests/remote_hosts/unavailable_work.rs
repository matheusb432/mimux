//! Deleting a session on a configured host, requests forwarded to it, uploads to it, and session
//! creation there, of a project's session, one outside every project, or one ensured: each is
//! refused at once while the server holds the host as not answering, naming the host and why, and
//! has the server try the host; one whose `ssh` does not reach a host the server held as answering
//! names the host the same way and marks it as not answering.

use std::time::{Duration, Instant};

use mimux_wire::pb::{
    self, file_service_client::FileServiceClient, project_service_client::ProjectServiceClient,
    terminal_session_service_client::TerminalSessionServiceClient,
};
use prost::Message as _;

use super::{
    RemoteFixture, remote_fixture, remote_fixture_with_tailnet,
    unavailable::{remote_host, scan_count, tailnet_status, wait_for_cause},
};
use crate::support;

/// Bounds a refusal decided from the server's own listing, far below an `ssh` connect timeout.
const REFUSAL_WAIT_MAX: Duration = Duration::from_secs(3);
/// Covers the spacing of the attempts a refusal requests, far below the two minutes Tailscale's
/// word that the machine is gone holds off `ssh` attempts otherwise.
const REQUESTED_ATTEMPT_WAIT_MAX: Duration = Duration::from_secs(10);

/// Work the tests ask of `notebook` through the server.
#[derive(Clone, Copy, Debug)]
enum Work {
    Deletion,
    Creation,
    ScratchStart,
    Ensure,
    ForwardedRead,
    Upload,
}

impl Work {
    async fn ask(self, fixture: &RemoteFixture) -> Result<(), tonic::Status> {
        let host = Some("notebook".to_owned());
        let channel = fixture.channel.clone();
        match self {
            Self::Deletion => TerminalSessionServiceClient::new(channel)
                .delete_terminal_session(pb::DeleteTerminalSessionRequest {
                    session_name: "alpha".to_owned(),
                    host,
                })
                .await
                .map(drop),
            Self::Creation => ProjectServiceClient::new(channel)
                .create_project_terminal_sessions(pb::CreateProjectTerminalSessionsRequest {
                    project_id: "ALP".to_owned(),
                    session_names: vec!["alpha-1".to_owned()],
                    host,
                })
                .await
                .map(drop),
            Self::ScratchStart => TerminalSessionServiceClient::new(channel)
                .start_scratch_terminal_session(pb::StartScratchTerminalSessionRequest {
                    name_base: "quake".to_owned(),
                    directory: None,
                    host,
                })
                .await
                .map(drop),
            Self::Ensure => TerminalSessionServiceClient::new(channel)
                .ensure_terminal_session(pb::EnsureTerminalSessionRequest {
                    session_name: "alpha".to_owned(),
                    host,
                })
                .await
                .map(drop),
            Self::ForwardedRead => FileServiceClient::new(channel)
                .read_file(pb::ReadFileRequest {
                    path: "/srv/alpha/notes.md".to_owned(),
                    host,
                    ..pb::ReadFileRequest::default()
                })
                .await
                .map(drop),
            Self::Upload => FileServiceClient::new(channel)
                .upload_project_file(pb::UploadProjectFileRequest {
                    project_id: "ALP".to_owned(),
                    directory_path: None,
                    file_name: "notes.md".to_owned(),
                    data: b"invented notes".to_vec(),
                    host,
                })
                .await
                .map(drop),
        }
    }

    /// The command the fixture's `ssh` names this work by.
    const fn command(self) -> &'static str {
        match self {
            Self::Deletion => "delete",
            Self::Creation | Self::Ensure => "create",
            Self::ScratchStart => "scratch",
            Self::ForwardedRead => "forward",
            Self::Upload => "upload",
        }
    }
}

/// The host a refusal names as not answering, with its detail.
fn refused_host(
    work: Work,
    refused: &tonic::Status,
) -> (pb::TerminalHostUnavailable, pb::ErrorDetail) {
    assert_eq!(
        refused.code(),
        tonic::Code::Unavailable,
        "{work:?}: {refused:?}"
    );
    assert_eq!(refused.message(), "notebook is not answering", "{work:?}");
    let mut detail = pb::ErrorDetail::decode(refused.details()).unwrap();
    assert_eq!(
        detail.reason(),
        pb::ErrorReason::HostUnavailable,
        "{work:?}"
    );
    let host = detail.host_unavailable.take().unwrap();
    assert_eq!(host.host, "notebook", "{work:?}");
    (host, detail)
}

/// Whether the server scans `notebook` again after its first `scans`, within
/// [`REQUESTED_ATTEMPT_WAIT_MAX`].
async fn scanned_since(fixture: &RemoteFixture, scans: usize) -> bool {
    tokio::time::timeout(REQUESTED_ATTEMPT_WAIT_MAX, async {
        while scan_count(fixture) == scans {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .is_ok()
}

/// The commands other than listings the fixture's `ssh` was asked to run while `notebook` did
/// not answer.
fn command_attempts(fixture: &RemoteFixture) -> Vec<String> {
    std::fs::read_to_string(fixture.sessions.with_extension("command-attempts"))
        .unwrap_or_default()
        .lines()
        .map(str::to_owned)
        .collect()
}

#[tokio::test]
async fn work_on_a_host_held_as_asleep_is_refused_at_once_naming_it_and_has_the_server_try_it() {
    let gone_at = jiff::Timestamp::now();
    let fixture = remote_fixture_with_tailnet(
        &["alpha"],
        Some("ssh: connect to host notebook-node port 22: Connection timed out\n"),
        support::RemoteHostTimerDivisor::WHOLE,
        Some(&tailnet_status(false, &gone_at.to_string(), "")),
    )
    .await;
    wait_for_cause(&fixture, pb::RemoteHostUnavailableCause::AsleepOrOff).await;

    for work in [
        Work::Deletion,
        Work::ScratchStart,
        Work::Ensure,
        Work::ForwardedRead,
        Work::Upload,
    ] {
        let scans = scan_count(&fixture);
        let started = Instant::now();
        let refused = work.ask(&fixture).await.unwrap_err();
        assert!(
            started.elapsed() < REFUSAL_WAIT_MAX,
            "refusing {work:?} took {:?}",
            started.elapsed()
        );
        let (host, _) = refused_host(work, &refused);
        assert_eq!(
            host.unavailability.unwrap().cause(),
            pb::RemoteHostUnavailableCause::AsleepOrOff,
            "{work:?}"
        );
        // Tailscale's word holds off every other attempt, so only the refusal's request tries it.
        assert!(
            scanned_since(&fixture, scans).await,
            "refusing {work:?} did not have the server try notebook"
        );
    }
    assert_eq!(
        command_attempts(&fixture),
        Vec::<String>::new(),
        "the server ran work on a host it holds as asleep"
    );
}

#[tokio::test]
async fn work_ssh_does_not_carry_to_a_host_held_as_answering_names_it_and_marks_it_not_answering() {
    for work in [
        Work::Deletion,
        Work::Creation,
        Work::ForwardedRead,
        Work::Upload,
    ] {
        let fixture = remote_fixture(&["alpha"]).await;
        fixture.wait_for_listing(&["alpha"]).await;
        std::fs::write(
            fixture.sessions.with_extension("offline"),
            "ssh: connect to host notebook port 22: Connection timed out\n",
        )
        .unwrap();

        let refused = work.ask(&fixture).await.unwrap_err();
        let (host, detail) = refused_host(work, &refused);
        assert_eq!(
            host.reason,
            "cannot reach notebook: ssh: connect to host notebook port 22: Connection timed out",
            "{work:?}"
        );
        if matches!(work, Work::Creation) {
            assert_eq!(detail.session_name.as_deref(), Some("alpha-1"));
            assert_eq!(detail.created_session_names, Vec::<String>::new());
        }
        let listed = remote_host(&fixture).await;
        assert!(
            matches!(
                listed.listing,
                Some(pb::remote_host_sessions::Listing::Unreachable(_))
            ),
            "{work:?} left notebook listed as {listed:?}"
        );
        assert_eq!(command_attempts(&fixture), [work.command()], "{work:?}");
    }
}

#[tokio::test]
async fn a_connection_lost_midway_marks_the_host_without_saying_the_host_ran_nothing() {
    let fixture = remote_fixture(&["alpha"]).await;
    fixture.wait_for_listing(&["alpha"]).await;
    std::fs::write(
        fixture.sessions.with_extension("offline"),
        "client_loop: send disconnect: Broken pipe\n",
    )
    .unwrap();

    let failed = Work::ForwardedRead.ask(&fixture).await.unwrap_err();
    assert_eq!(failed.code(), tonic::Code::Unavailable);
    assert_eq!(
        failed.message(),
        "cannot reach notebook: client_loop: send disconnect: Broken pipe"
    );
    assert!(
        failed.details().is_empty(),
        "a request that may have reached the host was refused as if it had not: {failed:?}"
    );
    let listed = remote_host(&fixture).await;
    assert!(
        matches!(
            listed.listing,
            Some(pb::remote_host_sessions::Listing::Unreachable(_))
        ),
        "{listed:?}"
    );
}
