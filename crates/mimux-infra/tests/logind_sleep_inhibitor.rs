use std::{
    io::{BufRead as _, BufReader, PipeReader, Read as _},
    num::NonZeroUsize,
    process::{Child, Command, Stdio},
    time::Duration,
};

use anyhow::Context as _;
use mimux_application::ports::SleepInhibitor as _;
use mimux_infra::logind_sleep_inhibitor::LogindSleepInhibitor;
use mimux_models::agents::AgentsWorking;
use tokio::sync::mpsc;

pub(super) struct BusDaemon(Child);

impl Drop for BusDaemon {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[derive(Debug, Eq, PartialEq)]
struct InhibitCall {
    what: String,
    who: String,
    why: String,
    mode: String,
}

/// Stands in for logind, handing each caller the write end of a pipe whose read end the test keeps.
struct FakeLogind {
    calls: mpsc::UnboundedSender<(InhibitCall, PipeReader)>,
}

#[zbus::interface(name = "org.freedesktop.login1.Manager")]
impl FakeLogind {
    fn inhibit(
        &self,
        what: String,
        who: String,
        why: String,
        mode: String,
    ) -> zbus::fdo::Result<zbus::zvariant::OwnedFd> {
        let (reader, writer) =
            std::io::pipe().map_err(|error| zbus::fdo::Error::Failed(error.to_string()))?;
        let call = InhibitCall {
            what,
            who,
            why,
            mode,
        };
        self.calls
            .send((call, reader))
            .map_err(|error| zbus::fdo::Error::Failed(error.to_string()))?;
        Ok(std::os::fd::OwnedFd::from(writer).into())
    }
}

pub(super) fn start_bus() -> anyhow::Result<(BusDaemon, String)> {
    let mut daemon = BusDaemon(
        Command::new("dbus-daemon")
            .args(["--session", "--nofork", "--print-address=1"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .context("starting dbus-daemon")?,
    );
    let mut address = String::new();
    BufReader::new(daemon.0.stdout.take().context("missing bus address")?)
        .read_line(&mut address)?;
    Ok((daemon, address.trim().to_owned()))
}

#[tokio::test]
async fn a_hold_blocks_sleep_in_mimux_name_until_it_drops() -> anyhow::Result<()> {
    let (_daemon, address) = start_bus()?;
    let (calls, mut received) = mpsc::unbounded_channel();
    let _logind = zbus::connection::Builder::address(address.as_str())?
        .name("org.freedesktop.login1")?
        .serve_at("/org/freedesktop/login1", FakeLogind { calls })?
        .build()
        .await?;
    let inhibitor = LogindSleepInhibitor::at_address(address);

    let hold = inhibitor
        .inhibit(AgentsWorking::new(NonZeroUsize::new(2).context("two")?))
        .await?;
    let (call, mut reader) = received.recv().await.context("logind saw no call")?;
    assert_eq!(
        call,
        InhibitCall {
            what: "sleep".to_owned(),
            who: "mimux".to_owned(),
            why: "2 agents working".to_owned(),
            mode: "block".to_owned(),
        }
    );

    drop(hold);
    let read = tokio::task::spawn_blocking(move || reader.read(&mut [0; 1]));
    let read = tokio::time::timeout(Duration::from_secs(5), read)
        .await
        .context("the inhibitor file stayed open after the hold dropped")???;
    assert_eq!(read, 0, "the hold closes its end of logind's file");
    Ok(())
}

#[tokio::test]
async fn a_missing_bus_fails_the_hold() {
    let directory = tempfile::tempdir().unwrap();
    let address = format!("unix:path={}", directory.path().join("no-bus").display());
    let inhibitor = LogindSleepInhibitor::at_address(address);

    let hold = inhibitor
        .inhibit(AgentsWorking::new(NonZeroUsize::MIN))
        .await;

    assert!(hold.is_err());
}
