//! `mimux-server demo`, which serves a disposable Mimux with sample data on loopback, so people can
//! try it, and the README can show it, without a service, configuration, or pairing.
//!
//! The demo keeps everything in one folder under the system's temporary directory and deletes it
//! when it stops: the sample home and projects, the configuration, and the server's data and state.
//! The server it starts runs with `--demo`, in an environment that points every home, data,
//! configuration, state, runtime, and temporary folder into that folder and keeps the tool path,
//! locale, and time zone from outside, so it reads and writes none of the user's folders; the
//! `environment` module lists each variable.
//!
//! The demo listens for requests to stop before it creates the folder, so one that arrives while it
//! starts also stops its server and deletes the folder. Its server stops once its standard input,
//! which the demo holds, ends, so it stops with the demo even when the demo is killed outright.

mod agent_terminal;
mod environment;
mod layout;
mod sample;

use std::{
    io::Write as _,
    net::{Ipv4Addr, SocketAddr, TcpListener},
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};

use anyhow::Context as _;
use futures_util::FutureExt as _;
use mimux_models::connections::{ConnectionOrigin, PairingGrant, SETUP_URL_FRAGMENT_PARAMETER};
use tokio::io::AsyncBufReadExt as _;

pub(crate) use self::agent_terminal::SampleAgentTerminal;
use self::layout::{DemoDirectory, DemoLayout};

/// The loopback port the demo listens at without `--port`, apart from the installed server's.
pub const DEMO_PORT_DEFAULT: u16 = 7690;

/// How long the demo's server may take to report that it listens.
const SERVER_START_TIMEOUT: Duration = Duration::from_mins(1);
/// How long the demo's server may take to stop after its input ends.
const SERVER_STOP_TIMEOUT: Duration = Duration::from_secs(10);
/// How much of the server's output a failure quotes.
const SERVER_LOG_TAIL_BYTES: usize = 4096;

/// Flags for `demo`.
#[derive(clap::Args, Debug)]
pub struct DemoArgs {
    /// Loopback port; `0` lets the system choose a free one.
    #[arg(long, default_value_t = DEMO_PORT_DEFAULT)]
    pub port: u16,
}

/// Prepares the sample workspace, serves it until asked to stop, and then deletes it.
pub(crate) async fn run(arguments: DemoArgs) -> anyhow::Result<()> {
    let mut stop_requests = StopRequests::listen()?;
    let directory = DemoDirectory::create()?;
    let served = serve(directory.layout(), arguments.port, &mut stop_requests).await;
    let removed = directory.remove();
    served?;
    removed?;
    // A hangup leaves no terminal to tell.
    let _ = writeln!(
        std::io::stderr(),
        "Stopped the demo and deleted its folder."
    );
    Ok(())
}

async fn serve(
    layout: &DemoLayout,
    requested_port: u16,
    stop_requests: &mut StopRequests,
) -> anyhow::Result<()> {
    if requested_port != 0 {
        ensure_port_free(requested_port)?;
    }
    // Preparing is brief local work, so a request to stop waits for it rather than cut it short.
    sample::prepare(layout).await?;
    if stop_requests.arrived() {
        return Ok(());
    }
    let mut server = DemoServer::start(layout, requested_port)?;
    let outcome = serve_until_stopped(&mut server, layout, stop_requests).await;
    server.stop().await;
    outcome
}

async fn serve_until_stopped(
    server: &mut DemoServer,
    layout: &DemoLayout,
    stop_requests: &mut StopRequests,
) -> anyhow::Result<()> {
    let address = tokio::select! {
        biased;
        () = stop_requests.next() => return Ok(()),
        address = server.listening_address() => address?,
    };
    let origin = ConnectionOrigin::parse(&format!("http://{address}"))
        .context("naming the demo's address")?;
    let pairing = sample::issue_pairing(layout, &origin).await?;
    print_welcome(layout, &pairing).context("printing the demo's link")?;
    tokio::select! {
        biased;
        () = stop_requests.next() => Ok(()),
        stopped = server.stopped() => Err(stopped),
    }
}

fn print_welcome(layout: &DemoLayout, pairing: &PairingGrant) -> std::io::Result<()> {
    let mut output = std::io::stdout().lock();
    writeln!(
        output,
        "Mimux demo, with sample data in {}",
        layout.root().display()
    )?;
    writeln!(
        output,
        "Open {} in your browser. The link works once, within {} minutes.",
        setup_link(pairing),
        mimux_application::connections::PAIRING_LIFETIME_SECONDS / 60
    )?;
    // A cookie belongs to a host whatever its port, so pairing replaces the cookie of a Mimux the
    // browser opens at the same address.
    writeln!(
        output,
        "If this browser also opens your own Mimux on this computer, use a private window: pairing \
         the demo would replace that Mimux's cookie."
    )?;
    writeln!(
        output,
        "Press Ctrl-C to stop the demo and delete its folder."
    )?;
    output.flush()
}

/// The link whose page spends `pairing`'s code at once to pair its own browser, and opens Home.
fn setup_link(pairing: &PairingGrant) -> String {
    format!(
        "{}/#{SETUP_URL_FRAGMENT_PARAMETER}={}",
        pairing.origin.as_str(),
        pairing.credential.expose()
    )
}

const fn loopback(port: u16) -> SocketAddr {
    SocketAddr::new(std::net::IpAddr::V4(Ipv4Addr::LOCALHOST), port)
}

/// Fails before the sample is prepared when something already listens at `port`.
fn ensure_port_free(port: u16) -> anyhow::Result<()> {
    TcpListener::bind(loopback(port))
        .map(drop)
        .with_context(|| {
            format!("port {port} is in use; choose another with `--port`, or `--port 0` for any")
        })
}

/// Ctrl-C, a termination request, and, on Unix, a hangup of the demo's terminal, listened for
/// from the demo's start so that each one stops its server and deletes its folder.
struct StopRequests {
    #[cfg(unix)]
    signals: [tokio::signal::unix::Signal; 3],
    #[cfg(windows)]
    interrupt: tokio::signal::windows::CtrlC,
    #[cfg(windows)]
    close: tokio::signal::windows::CtrlClose,
}

impl StopRequests {
    fn listen() -> anyhow::Result<Self> {
        #[cfg(unix)]
        {
            use tokio::signal::unix::{SignalKind, signal};

            let listen = |kind| signal(kind).context("listening for requests to stop the demo");
            Ok(Self {
                signals: [
                    listen(SignalKind::interrupt())?,
                    listen(SignalKind::terminate())?,
                    listen(SignalKind::hangup())?,
                ],
            })
        }
        #[cfg(windows)]
        {
            let context = "listening for requests to stop the demo";
            Ok(Self {
                interrupt: tokio::signal::windows::ctrl_c().context(context)?,
                close: tokio::signal::windows::ctrl_close().context(context)?,
            })
        }
    }

    /// Waits for a request, which returns at once for one that arrived earlier.
    async fn next(&mut self) {
        #[cfg(unix)]
        {
            let [interrupt, terminate, hangup] = &mut self.signals;
            tokio::select! {
                _ = interrupt.recv() => {}
                _ = terminate.recv() => {}
                _ = hangup.recv() => {}
            }
        }
        #[cfg(windows)]
        tokio::select! {
            _ = self.interrupt.recv() => {}
            _ = self.close.recv() => {}
        }
    }

    /// Whether a request arrived since the demo started listening, without waiting for one.
    fn arrived(&mut self) -> bool {
        self.next().now_or_never().is_some()
    }
}

/// The demo's server, which stops once its standard input, held here, ends.
struct DemoServer {
    process: tokio::process::Child,
    /// Held apart from `process`, whose `wait` would close it first.
    input: tokio::process::ChildStdin,
    listening: tokio::sync::oneshot::Receiver<SocketAddr>,
    log: PathBuf,
}

impl DemoServer {
    /// Starts this executable as the demo's server on `port`, in the demo's folder and
    /// environment, with its output in the server log.
    fn start(layout: &DemoLayout, port: u16) -> anyhow::Result<Self> {
        let executable = std::env::current_exe().context("locating mimux-server")?;
        let log_path = layout.server_log();
        let log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)
            .context("creating the server log")?;
        let environment =
            environment::server_environment(std::env::vars_os(), layout, &login_shell());
        let mut command = tokio::process::Command::new(executable);
        command
            .args(["--demo", "--interface", "127.0.0.1", "--port"])
            .arg(port.to_string())
            // The browser opens WebTransport at the page's loopback address and learns its port.
            .args([
                "--webtransport-interface",
                "127.0.0.1",
                "--webtransport-port",
                "0",
            ])
            .env_clear()
            .envs(environment)
            .current_dir(layout.root())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(log.try_clone().context("sharing the server log")?)
            .kill_on_drop(true);
        // Its own process group keeps Ctrl-C at the terminal for the demo, which stops it in order.
        #[cfg(unix)]
        command.process_group(0);
        let mut process = command.spawn().context("starting the demo's server")?;
        let input = process
            .stdin
            .take()
            .context("holding the demo's server input")?;
        let output = process.stdout.take().context("reading the demo's server")?;
        let (reported, listening) = tokio::sync::oneshot::channel();
        tokio::spawn(log_output(output, log, reported));
        Ok(Self {
            process,
            input,
            listening,
            log: log_path,
        })
    }

    /// The address the server reports once it listens, or why it stopped or took too long first.
    async fn listening_address(&mut self) -> anyhow::Result<SocketAddr> {
        let started = async {
            match (&mut self.listening).await {
                Ok(address) => Ok(address),
                Err(_) => Err(self.stopped().await),
            }
        };
        tokio::time::timeout(SERVER_START_TIMEOUT, started)
            .await
            .unwrap_or_else(|_| {
                Err(anyhow::anyhow!(
                    "the demo's server did not listen within {SERVER_START_TIMEOUT:?}:\n{}",
                    log_tail(&self.log)
                ))
            })
    }

    /// Waits for the server to stop on its own, and describes how, with the end of its log.
    async fn stopped(&mut self) -> anyhow::Error {
        match self.process.wait().await {
            Ok(status) => anyhow::anyhow!(
                "the demo's server stopped ({status}):\n{}",
                log_tail(&self.log)
            ),
            Err(error) => anyhow::Error::new(error).context("waiting for the demo's server"),
        }
    }

    /// Ends the server's input, which asks it to stop, and kills it once it outlasts its wait.
    async fn stop(mut self) {
        drop(self.input);
        if tokio::time::timeout(SERVER_STOP_TIMEOUT, self.process.wait())
            .await
            .is_err()
        {
            let _ = self.process.kill().await;
        }
    }
}

/// Appends the server's standard output to its log, and sends `reported` the address of its
/// ready line, until the output ends.
async fn log_output(
    output: tokio::process::ChildStdout,
    mut log: std::fs::File,
    reported: tokio::sync::oneshot::Sender<SocketAddr>,
) {
    let mut output = tokio::io::BufReader::new(output);
    let mut reported = Some(reported);
    let mut line = Vec::new();
    loop {
        line.clear();
        match output.read_until(b'\n', &mut line).await {
            Ok(0) | Err(_) => return,
            Ok(_) => {}
        }
        if let Some(address) =
            crate::process_root::ready_line_address(&String::from_utf8_lossy(&line))
            && let Some(reported) = reported.take()
        {
            let _ = reported.send(address);
        }
        let _ = log.write_all(&line);
    }
}

/// The shell the demo's terminals run, whose start-up files the sample home holds.
fn login_shell() -> PathBuf {
    let bash = Path::new("/bin/bash");
    if bash.is_file() {
        bash.to_path_buf()
    } else {
        PathBuf::from("/bin/sh")
    }
}

/// The end of the server's output, for a failure the folder's deletion would otherwise hide.
fn log_tail(log: &Path) -> String {
    let output = std::fs::read(log).unwrap_or_default();
    let start = output.len().saturating_sub(SERVER_LOG_TAIL_BYTES);
    String::from_utf8_lossy(&output[start..]).into_owned()
}
