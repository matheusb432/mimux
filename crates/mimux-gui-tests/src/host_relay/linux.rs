use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use anyhow::Context as _;
use mimux_wire::{
    pb,
    streaming::FRAME_BYTES_MAX,
    terminal::{
        TERMINAL_DATA_BYTES_MAX, TerminalClientFrame, TerminalData, TerminalReconnectPolicy,
        TerminalServerFrame, TerminalStreamState, TerminalTarget, TerminalVisibility,
        decode_terminal_client_frame, decode_terminal_hello, encode_terminal_server_frame,
    },
};
use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};
use prost::Message as _;

/// Names the directory the stand-in reads and records in.
const DIRECTORY_VARIABLE: &str = "MIMUX_TEST_HOST_DIRECTORY";
/// The exit status `ssh` reports when it loses its connection.
const SSH_FAILURE_EXIT_CODE: u32 = 255;

type Output = Arc<Mutex<std::io::Stdout>>;

pub(super) fn run() -> anyhow::Result<()> {
    let directory = PathBuf::from(
        std::env::var_os(DIRECTORY_VARIABLE).context("the stand-in names no directory")?,
    );
    let hello = read_frame(&mut std::io::stdin().lock())?
        .context("the relay's input ended before its hello")?;
    let hello = decode_terminal_hello(pb::TerminalClientHello::decode(hello.as_slice())?)?;
    let TerminalTarget::Named(session) = hello.target else {
        anyhow::bail!("a relay shows a named session");
    };
    record(
        &directory.join("remote-attachments"),
        &format!("{} {}", session.name(), visibility(hello.visibility)),
    )?;
    while directory.join("remote-hold").exists() {
        std::thread::sleep(Duration::from_millis(50));
    }
    let pty = native_pty_system().openpty(PtySize {
        rows: hello.dimensions.rows(),
        cols: hello.dimensions.columns(),
        pixel_width: 0,
        pixel_height: 0,
    })?;
    let mut command = CommandBuilder::new("bash");
    command.arg(directory.join("remote-program"));
    command.env("ATTACHED", "REMOTE_ATTACHED");
    command.env("TERM", "xterm-256color");
    let mut child = pty.slave.spawn_command(command)?;
    drop(pty.slave);
    let reader = pty.master.try_clone_reader()?;
    let writer = pty.master.take_writer()?;
    let output: Output = Arc::new(Mutex::new(std::io::stdout()));
    write_frame(
        &output,
        &TerminalServerFrame::Hello {
            reconnect_policy: TerminalReconnectPolicy::Automatic,
            stream_state: TerminalStreamState::Fresh,
            multiplexer: None,
        },
    )?;
    let pumped = Arc::clone(&output);
    let pumping = std::thread::spawn(move || pump_output(reader, &pumped));
    std::thread::spawn(move || {
        pump_input(writer, pty.master.as_ref(), &directory);
        // The relay's input ended, as when this machine detached it.
        std::process::exit(0);
    });
    let status = child.wait()?;
    let _ = pumping.join();
    if status.exit_code() == SSH_FAILURE_EXIT_CODE {
        std::process::exit(i32::try_from(SSH_FAILURE_EXIT_CODE)?);
    }
    write_frame(&output, &TerminalServerFrame::Ended)?;
    Ok(())
}

/// Sends the program's output until its terminal closes.
fn pump_output(mut reader: Box<dyn Read + Send>, output: &Output) {
    let mut buffer = vec![0; TERMINAL_DATA_BYTES_MAX];
    while let Ok(read @ 1..) = reader.read(&mut buffer) {
        let Ok(data) = TerminalData::try_new(buffer[..read].to_vec()) else {
            return;
        };
        if write_frame(output, &TerminalServerFrame::Output(data)).is_err() {
            return;
        }
    }
}

/// Applies the relay's input frames until its input ends.
fn pump_input(mut writer: Box<dyn Write + Send>, master: &dyn MasterPty, directory: &Path) {
    while let Ok(Some(frame)) = read_frame(&mut std::io::stdin().lock()) {
        let applied = match decode_terminal_client_frame(frame.as_slice()) {
            Ok(TerminalClientFrame::Input(data) | TerminalClientFrame::AutomaticInput(data)) => {
                writer.write_all(data.as_bytes()).is_ok()
            }
            Ok(TerminalClientFrame::Resize(dimensions)) => master
                .resize(PtySize {
                    rows: dimensions.rows(),
                    cols: dimensions.columns(),
                    pixel_width: 0,
                    pixel_height: 0,
                })
                .is_ok(),
            Ok(TerminalClientFrame::Visibility(change)) => record(
                &directory.join("remote-flags"),
                visibility(change.visibility()),
            )
            .is_ok(),
            Ok(TerminalClientFrame::ResumeProbe(_) | TerminalClientFrame::Show(_)) | Err(_) => true,
        };
        if !applied {
            return;
        }
    }
}

const fn visibility(visibility: TerminalVisibility) -> &'static str {
    match visibility {
        TerminalVisibility::Shown => "shown",
        TerminalVisibility::Hidden => "hidden",
    }
}

fn record(path: &Path, line: &str) -> std::io::Result<()> {
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    // One write per line: relays record concurrently, and `writeln!` writes the line and its end
    // separately, which interleaves them.
    file.write_all(format!("{line}\n").as_bytes())
}

fn read_frame(input: &mut impl Read) -> anyhow::Result<Option<Vec<u8>>> {
    let mut length = [0; 4];
    if input.read_exact(&mut length).is_err() {
        return Ok(None);
    }
    let length = u32::from_be_bytes(length) as usize;
    anyhow::ensure!(length <= FRAME_BYTES_MAX, "a frame of {length} bytes");
    let mut frame = vec![0; length];
    input.read_exact(&mut frame)?;
    Ok(Some(frame))
}

fn write_frame(output: &Output, frame: &TerminalServerFrame) -> std::io::Result<()> {
    let frame = encode_terminal_server_frame(frame);
    let length = u32::try_from(frame.len()).map_err(std::io::Error::other)?;
    let mut output = output.lock().unwrap_or_else(PoisonError::into_inner);
    output.write_all(&length.to_be_bytes())?;
    output.write_all(&frame)?;
    output.flush()
}
