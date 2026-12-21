#![cfg(test)]

//! `mimux-dev demo` serves a disposable Mimux with sample data from a folder of its own under the
//! temporary directory, leaves the folders of the user who runs it as they were, and stops its
//! server and deletes its folder whichever way it is asked to stop.

use std::{
    collections::BTreeMap,
    io::{BufRead as _, BufReader, Read as _},
    net::{SocketAddr, TcpStream},
    path::{Path, PathBuf},
    process::{Child, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use mimux_models::{
    agents::{AgentActivity, AgentAnswer, AgentPending, AgentText, AgentTurnEnding},
    connections::SETUP_URL_FRAGMENT_PARAMETER,
};
use mimux_wire::{
    agents::AgentAnswerRequest,
    pb::{
        self, GetActiveProfileRequest, PairDeviceRequest, agent_service_client::AgentServiceClient,
        connection_service_client::ConnectionServiceClient,
        profile_service_client::ProfileServiceClient,
    },
};

use crate::support;

/// Bounds the demo's start: migrating and seeding its database, then its server's own start.
const START_WAIT: Duration = Duration::from_mins(1);
/// Bounds the demo's stop: its server's shutdown, then deleting its folder.
const STOP_WAIT: Duration = Duration::from_secs(30);
/// Bounds the first response of a stream the demo's server opened.
const FIRST_RESPONSE_WAIT: Duration = Duration::from_secs(10);

#[tokio::test]
async fn the_demo_serves_its_sample_workspace_and_leaves_the_user_folders_as_they_were() {
    let root = tempfile::tempdir().unwrap();
    let temporary = root.path().join("tmp");
    std::fs::create_dir_all(&temporary).unwrap();
    let command = support::server_command(root.path(), &[]);
    support::migrate_data_home(&root.path().join("xdg-data"));
    let before = snapshot(root.path(), &temporary);
    let mut demo = DemoProcess::start(command, &temporary);

    let link = demo.setup_link();
    let origin = link.origin().ascii_serialization();
    let shell = reqwest::get(format!("{origin}/index.html")).await.unwrap();
    assert!(shell.status().is_success());
    assert!(
        shell.headers()[reqwest::header::CONTENT_TYPE]
            .to_str()
            .unwrap()
            .starts_with("text/html")
    );
    let channel = tonic::transport::Endpoint::from_shared(origin.clone())
        .unwrap()
        .connect()
        .await
        .unwrap();
    let browser = PairedBrowser::pair(&channel, &origin, setup_code(&link)).await;
    let profile = ProfileServiceClient::new(channel.clone())
        .get_active_profile(browser.request(GetActiveProfileRequest {}))
        .await
        .unwrap()
        .into_inner()
        .profile
        .unwrap();
    assert_eq!(profile.name, "Demo");
    assert_eq!(
        profile
            .projects
            .iter()
            .map(|project| project.project_id.as_str())
            .collect::<Vec<_>>(),
        ["TODO", "WEB"]
    );
    let agents = browser.local_agents(&channel).await;
    assert_eq!(agents.as_slice().len(), 3, "{agents:?}");
    assert!(
        agents.as_slice().iter().any(|agent| matches!(
            &agent.activity,
            AgentActivity::Waiting(AgentPending::Permission(step))
                if step.summary == AgentText::from_text("cargo test")
        )),
        "no sample agent waits for permission: {agents:?}"
    );

    let stopped = demo.stop("TERM");
    assert!(
        stopped.success,
        "the demo failed to stop: {}",
        stopped.errors
    );
    assert_eq!(
        std::fs::read_dir(&temporary).unwrap().count(),
        0,
        "the demo left its folder behind"
    );
    assert_eq!(snapshot(root.path(), &temporary), before);
}

#[tokio::test]
async fn answering_the_waiting_sample_agent_moves_it_on() {
    for (answer, expected) in [
        (AgentAnswer::AllowOnce, AgentActivity::Working),
        (
            AgentAnswer::Deny,
            AgentActivity::Done(Some(AgentTurnEnding::Aborted)),
        ),
    ] {
        let root = tempfile::tempdir().unwrap();
        let temporary = root.path().join("tmp");
        std::fs::create_dir_all(&temporary).unwrap();
        let mut demo = DemoProcess::start(support::server_command(root.path(), &[]), &temporary);
        let link = demo.setup_link();
        let origin = link.origin().ascii_serialization();
        let channel = tonic::transport::Endpoint::from_shared(origin.clone())
            .unwrap()
            .connect()
            .await
            .unwrap();
        let browser = PairedBrowser::pair(&channel, &origin, setup_code(&link)).await;
        let agents = browser.local_agents(&channel).await;
        let waiting = agents
            .as_slice()
            .iter()
            .find(|agent| matches!(agent.activity, AgentActivity::Waiting(_)))
            .unwrap();

        AgentServiceClient::new(channel.clone())
            .answer_agent(
                browser.request(pb::AnswerAgentRequest::from(&AgentAnswerRequest {
                    host: None,
                    thread: waiting.thread.clone(),
                    revision: waiting.activity_revision,
                    answer: answer.clone(),
                })),
            )
            .await
            .unwrap();

        let agents = browser.local_agents(&channel).await;
        let answered = agents
            .as_slice()
            .iter()
            .find(|agent| agent.thread == waiting.thread)
            .unwrap();
        assert_eq!(answered.activity, expected, "{answer:?}");
    }
}

#[test]
fn a_hangup_or_an_interrupt_stops_the_demos_server_and_deletes_its_folder() {
    for signal in ["HUP", "INT"] {
        let root = tempfile::tempdir().unwrap();
        let temporary = root.path().join("tmp");
        std::fs::create_dir_all(&temporary).unwrap();
        let mut demo = DemoProcess::start(support::server_command(root.path(), &[]), &temporary);
        let link = demo.setup_link();
        let address: SocketAddr = link.socket_addrs(|| None).unwrap()[0];

        let stopped = demo.stop(signal);

        assert!(
            stopped.success,
            "SIG{signal} failed to stop the demo: {}",
            stopped.errors
        );
        assert!(
            TcpStream::connect(address).is_err(),
            "the demo's server still listens after SIG{signal}"
        );
        assert_eq!(
            std::fs::read_dir(&temporary).unwrap().count(),
            0,
            "the demo left its folder behind after SIG{signal}"
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn the_demos_server_stops_with_the_demo_even_when_the_demo_is_killed() {
    let root = tempfile::tempdir().unwrap();
    let temporary = root.path().join("tmp");
    std::fs::create_dir_all(&temporary).unwrap();
    let mut demo = DemoProcess::start(support::server_command(root.path(), &[]), &temporary);
    let address: SocketAddr = demo.setup_link().socket_addrs(|| None).unwrap()[0];
    let servers = std::fs::read_dir(format!("/proc/{}/task", demo.0.id()))
        .unwrap()
        .map(|task| {
            std::fs::read_to_string(task.unwrap().path().join("children")).unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ");

    demo.kill();

    let deadline = Instant::now() + STOP_WAIT;
    while TcpStream::connect(address).is_ok() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(50));
    }
    let listening = TcpStream::connect(address).is_ok();
    if listening {
        let _ = std::process::Command::new("kill")
            .arg("-KILL")
            .args(servers.split_whitespace())
            .status();
    }
    assert!(
        !listening,
        "the demo's server still listened {STOP_WAIT:?} after the demo was killed"
    );
}

/// The code the setup link carries in its fragment.
fn setup_code(link: &url::Url) -> String {
    link.fragment()
        .and_then(|fragment| fragment.strip_prefix(&format!("{SETUP_URL_FRAGMENT_PARAMETER}=")))
        .unwrap()
        .to_owned()
}

/// A browser the demo's setup code paired, which calls as a page the demo served does.
struct PairedBrowser {
    origin: String,
    cookie: String,
}

impl PairedBrowser {
    async fn pair(channel: &tonic::transport::Channel, origin: &str, code: String) -> Self {
        let mut pairing = tonic::Request::new(PairDeviceRequest {
            credential: code,
            label: "Demo browser".to_owned(),
            credential_in_response: false,
        });
        pairing
            .metadata_mut()
            .insert("origin", origin.parse().unwrap());
        let paired = ConnectionServiceClient::new(channel.clone())
            .pair_device(pairing)
            .await
            .unwrap();
        let cookie = paired
            .metadata()
            .get("set-cookie")
            .unwrap()
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned();
        Self {
            origin: origin.to_owned(),
            cookie,
        }
    }

    fn request<T>(&self, message: T) -> tonic::Request<T> {
        let mut request = tonic::Request::new(message);
        request
            .metadata_mut()
            .insert("cookie", self.cookie.parse().unwrap());
        request
            .metadata_mut()
            .insert("origin", self.origin.parse().unwrap());
        request
    }

    /// The agents of the demo's machine, from the first response of their stream.
    async fn local_agents(
        &self,
        channel: &tonic::transport::Channel,
    ) -> mimux_models::agents::AgentStatuses {
        let bootstrap = ConnectionServiceClient::new(channel.clone())
            .open_stream_connection(self.request(pb::OpenStreamConnectionRequest {}))
            .await
            .unwrap()
            .into_inner();
        let connection = support::streaming::StreamConnection::connect(bootstrap, &self.origin)
            .await
            .unwrap();
        let mut stream = connection
            .open(pb::stream_open::Request::Agents(pb::WatchAgentsRequest {
                local_only: true,
                ..pb::WatchAgentsRequest::default()
            }))
            .await
            .unwrap();
        let response: pb::WatchAgentsResponse =
            tokio::time::timeout(FIRST_RESPONSE_WAIT, stream.message())
                .await
                .unwrap()
                .unwrap()
                .unwrap();
        mimux_wire::agents::follow_agents(None, response)
            .unwrap()
            .local
    }
}

/// What a folder holds: each entry under it by its path, with a file's contents.
fn snapshot(root: &Path, skipped: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    let mut entries = BTreeMap::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in std::fs::read_dir(&directory).unwrap() {
            let path = entry.unwrap().path();
            if path == skipped {
                continue;
            }
            let metadata = std::fs::symlink_metadata(&path).unwrap();
            if metadata.is_dir() {
                pending.push(path.clone());
                entries.insert(path, None);
            } else if metadata.is_file() {
                let contents = std::fs::read(&path).unwrap();
                entries.insert(path, Some(contents));
            } else {
                entries.insert(path, None);
            }
        }
    }
    entries
}

/// A running `demo`, killed and reaped on drop, including after a failed assertion; its server
/// stops with it once its input ends.
struct DemoProcess(Child);

struct DemoExit {
    success: bool,
    errors: String,
}

impl DemoProcess {
    /// Starts `demo` on a free port through `command`, an isolated server command, with its
    /// folder under `temporary`.
    fn start(mut command: std::process::Command, temporary: &Path) -> Self {
        Self(
            command
                .env("TMPDIR", temporary)
                .args(["demo", "--port", "0"])
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .unwrap(),
        )
    }

    /// Reads the demo's output until it prints its setup link, and fails with the demo's errors
    /// when it ends or takes too long first.
    fn setup_link(&mut self) -> url::Url {
        let stdout = self.0.stdout.take().unwrap();
        let (sender, receiver) = mpsc::channel();
        thread::spawn(move || {
            let _ = BufReader::new(stdout)
                .lines()
                .try_for_each(|line| sender.send(line));
        });
        let marker = format!("#{SETUP_URL_FRAGMENT_PARAMETER}=");
        let deadline = Instant::now() + START_WAIT;
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let next_line = receiver.recv_timeout(remaining).ok().and_then(Result::ok);
            let errors = if next_line.is_none() {
                self.kill()
            } else {
                String::new()
            };
            assert!(
                next_line.is_some(),
                "the demo printed no setup link within {START_WAIT:?}:\n{errors}"
            );
            let line = next_line.unwrap();
            if let Some(word) = line
                .split_whitespace()
                .find(|word| word.starts_with("http://") && word.contains(&marker))
            {
                let setup_link = url::Url::parse(word).unwrap();
                assert_eq!(setup_link.host_str(), Some("127.0.0.1"));
                return setup_link;
            }
        }
    }

    /// Sends the demo `signal`, such as `TERM` as a service manager or `kill` would, and waits
    /// for it to finish.
    fn stop(&mut self, signal: &str) -> DemoExit {
        let signalled = std::process::Command::new("kill")
            .args(["-s", signal, &self.0.id().to_string()])
            .status()
            .unwrap();
        assert!(signalled.success(), "could not signal the demo");
        let deadline = Instant::now() + STOP_WAIT;
        let status = loop {
            if let Some(status) = self.0.try_wait().unwrap() {
                break status;
            }
            assert!(
                Instant::now() < deadline,
                "the demo did not stop within {STOP_WAIT:?}"
            );
            thread::sleep(Duration::from_millis(50));
        };
        DemoExit {
            success: status.success(),
            errors: self.errors(),
        }
    }

    /// Kills the demo, which ends its server's input, and returns what it wrote to its errors.
    fn kill(&mut self) -> String {
        let _ = self.0.kill();
        let _ = self.0.wait();
        self.errors()
    }

    fn errors(&mut self) -> String {
        let mut errors = String::new();
        if let Some(mut stderr) = self.0.stderr.take() {
            let _ = stderr.read_to_string(&mut errors);
        }
        errors
    }
}

impl Drop for DemoProcess {
    fn drop(&mut self) {
        if matches!(self.0.try_wait(), Ok(None)) {
            self.kill();
        }
    }
}
