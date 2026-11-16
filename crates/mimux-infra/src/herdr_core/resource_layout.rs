//! herdr-core's core, its holders, and the program each session's terminal started, which
//! resource monitors attribute `/proc` usage by.
//!
//! The reader asks the core's socket directly: `hc` starts a core when none answers, and a
//! reading must not.

use std::{path::PathBuf, time::Duration};

use mimux_models::resource_monitors::reading::HerdrCoreReading;
use thiserror::Error;

const LAYOUT_TIMEOUT: Duration = Duration::from_secs(1);
const STATUS_ID: u64 = 1;
const LIST_ID: u64 = 2;

#[derive(Debug, Error)]
pub enum HerdrCoreResourceLayoutError {
    #[error("asking herdr-core for its core, holders, and terminals failed")]
    Failed(#[source] anyhow::Error),
    #[error("herdr-core did not describe its core, holders, and terminals in time")]
    TimedOut,
}

/// Reads herdr-core's processes from the socket of one core.
#[derive(Clone, Debug)]
pub struct HerdrCoreResources {
    socket: PathBuf,
}

impl HerdrCoreResources {
    /// Asks the core listening on `socket`, such as
    /// [`default_core_socket_path`](super::default_core_socket_path).
    #[must_use]
    pub const fn at(socket: PathBuf) -> Self {
        Self { socket }
    }

    /// The core's process, its holders' processes, and each session terminal's program; `None`
    /// while no core listens.
    pub async fn read_layout(
        &self,
    ) -> Result<Option<HerdrCoreReading>, HerdrCoreResourceLayoutError> {
        tokio::time::timeout(LAYOUT_TIMEOUT, self.read_layout_within())
            .await
            .map_err(|_| HerdrCoreResourceLayoutError::TimedOut)?
            .map_err(HerdrCoreResourceLayoutError::Failed)
    }

    /// herdr-core's socket is a Unix socket, so no core listens elsewhere.
    #[cfg(not(unix))]
    async fn read_layout_within(&self) -> anyhow::Result<Option<HerdrCoreReading>> {
        Ok(None)
    }

    #[cfg(unix)]
    async fn read_layout_within(&self) -> anyhow::Result<Option<HerdrCoreReading>> {
        use std::io::ErrorKind;

        use anyhow::Context as _;
        use serde_json::json;
        use tokio::{io::BufReader, net::UnixStream};

        use super::{
            connection::line_call,
            reply::{CoreStatus, TerminalListing},
        };

        let stream = match UnixStream::connect(&self.socket).await {
            Ok(stream) => stream,
            Err(error)
                if matches!(
                    error.kind(),
                    ErrorKind::NotFound | ErrorKind::ConnectionRefused
                ) =>
            {
                return Ok(None);
            }
            Err(error) => {
                return Err(error).with_context(|| {
                    format!("connecting to herdr-core at {}", self.socket.display())
                });
            }
        };
        let (output, mut input) = stream.into_split();
        let mut output = BufReader::new(output);
        let status = line_call(
            &mut input,
            &mut output,
            STATUS_ID,
            "server.status",
            &json!({}),
        )
        .await?;
        let listing = line_call(
            &mut input,
            &mut output,
            LIST_ID,
            "terminal.list",
            &json!({}),
        )
        .await?;
        let status: CoreStatus = serde_json::from_value(status)
            .context("herdr-core described its core in another shape")?;
        let listing: TerminalListing = serde_json::from_value(listing)
            .context("herdr-core listed terminals in another shape")?;
        Ok(Some(status.into_resource_reading(listing)))
    }
}

#[cfg(all(test, unix))]
mod tests {
    use mimux_models::{
        SessionName,
        resource_monitors::{ProcessId, reading::PaneReading},
    };
    use tokio::{
        io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader},
        net::UnixListener,
    };

    use super::*;

    /// A socket that answers each request line with the next of `replies`, then hangs up.
    #[allow(clippy::unwrap_used, reason = "test setup")]
    fn answering_socket(
        directory: &tempfile::TempDir,
        replies: Vec<String>,
    ) -> (PathBuf, tokio::task::JoinHandle<Vec<String>>) {
        let socket = directory.path().join("default.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        (socket, tokio::spawn(answer_lines(listener, replies)))
    }

    /// The request lines one connection sent before `replies` ran out or it hung up.
    #[allow(clippy::unwrap_used, reason = "test setup")]
    async fn answer_lines(listener: UnixListener, replies: Vec<String>) -> Vec<String> {
        let (stream, _) = listener.accept().await.unwrap();
        let (output, mut input) = stream.into_split();
        let mut lines = BufReader::new(output).lines();
        let mut requests = Vec::new();
        for reply in replies {
            let Some(request) = lines.next_line().await.unwrap() else {
                break;
            };
            requests.push(request);
            input
                .write_all(format!("{reply}\n").as_bytes())
                .await
                .unwrap();
        }
        requests
    }

    #[tokio::test]
    async fn one_connection_asks_for_the_core_then_its_terminals() {
        let directory = tempfile::tempdir().unwrap();
        let (socket, server) = answering_socket(
            &directory,
            vec![
                r#"{"id":1,"jsonrpc":"2.0","result":{"pid":20,"holders":[{"pid":21,"instance":"a","current":true,"terminals":1}]}}"#.to_owned(),
                r#"{"id":2,"jsonrpc":"2.0","result":{"hidden_finished":0,"machines":[],"terminals":[{"address":"t1","name":"work","state":"live","pid":31}]}}"#.to_owned(),
            ],
        );

        let reading = HerdrCoreResources::at(socket)
            .read_layout()
            .await
            .unwrap()
            .unwrap();

        assert_eq!(
            reading,
            HerdrCoreReading {
                core_pid: ProcessId::new(20),
                holder_pids: vec![ProcessId::new(21)],
                terminals: vec![PaneReading {
                    session: SessionName::try_new("work".to_owned()).unwrap(),
                    pid: ProcessId::new(31),
                }],
            }
        );
        let methods = server
            .await
            .unwrap()
            .iter()
            .map(|request| {
                serde_json::from_str::<serde_json::Value>(request).unwrap()["method"]
                    .as_str()
                    .unwrap()
                    .to_owned()
            })
            .collect::<Vec<_>>();
        assert_eq!(methods, ["server.status", "terminal.list"]);
    }

    #[tokio::test]
    async fn no_core_listening_reads_as_absent_and_a_refusal_as_a_failure() {
        let directory = tempfile::tempdir().unwrap();
        assert!(
            HerdrCoreResources::at(directory.path().join("default.sock"))
                .read_layout()
                .await
                .unwrap()
                .is_none()
        );
        // A socket file a stopped core left behind refuses connections.
        let stale = directory.path().join("stale.sock");
        drop(std::os::unix::net::UnixListener::bind(&stale).unwrap());
        assert!(
            HerdrCoreResources::at(stale)
                .read_layout()
                .await
                .unwrap()
                .is_none()
        );

        let (socket, _server) = answering_socket(
            &directory,
            vec![r#"{"id":1,"jsonrpc":"2.0","error":{"code":-32000,"message":"busy"}}"#.to_owned()],
        );
        let error = HerdrCoreResources::at(socket)
            .read_layout()
            .await
            .unwrap_err();
        assert!(
            format!("{:#}", anyhow::Error::new(error)).contains("busy"),
            "the refusal names herdr-core's reason"
        );
    }

    #[tokio::test]
    async fn a_core_that_does_not_answer_times_out() {
        let directory = tempfile::tempdir().unwrap();
        let socket = directory.path().join("default.sock");
        let _listener = UnixListener::bind(&socket).unwrap();

        assert!(matches!(
            HerdrCoreResources::at(socket).read_layout().await,
            Err(HerdrCoreResourceLayoutError::TimedOut)
        ));
    }
}
