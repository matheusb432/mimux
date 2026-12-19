use std::{
    fs::{File, OpenOptions},
    io::{self, IsTerminal as _, Read as _, Write as _},
    os::unix::fs::OpenOptionsExt as _,
};

use anyhow::{Context as _, ensure};
use mimux_wire::terminal::TerminalDimensions;
use nix::sys::termios::{self, SetArg, Termios};
use tokio::io::unix::AsyncFd;

pub(super) struct Tty {
    descriptor: AsyncFd<File>,
    original: Termios,
}

impl Tty {
    pub(super) fn open() -> anyhow::Result<Self> {
        ensure!(
            io::stdin().is_terminal() && io::stdout().is_terminal(),
            "terminal attach requires an interactive terminal"
        );
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(nix::libc::O_NONBLOCK)
            .open("/dev/tty")
            .context("opening the controlling terminal")?;
        let original = termios::tcgetattr(&file).context("reading terminal mode")?;
        // SAFETY: The File owns the open tty and stays in the AsyncFd until drop.
        let descriptor = unsafe { AsyncFd::register(file) }.context("registering terminal I/O")?;
        let mut raw = original.clone();
        termios::cfmakeraw(&mut raw);
        termios::tcsetattr(descriptor.get_ref(), SetArg::TCSANOW, &raw)
            .context("enabling raw terminal input")?;
        Ok(Self {
            descriptor,
            original,
        })
    }

    pub(super) async fn read(&self, buffer: &mut [u8]) -> io::Result<usize> {
        loop {
            let mut guard = self.descriptor.readable().await?;
            if let Ok(result) = guard.try_io(|inner| inner.get_ref().read(buffer)) {
                return result;
            }
        }
    }

    pub(super) async fn write(&self, mut bytes: &[u8]) -> io::Result<()> {
        while !bytes.is_empty() {
            let mut guard = self.descriptor.writable().await?;
            let Ok(result) = guard.try_io(|inner| inner.get_ref().write(bytes)) else {
                continue;
            };
            let written = result?;
            if written == 0 {
                return Err(io::ErrorKind::WriteZero.into());
            }
            bytes = &bytes[written..];
        }
        Ok(())
    }

    pub(super) fn discard_input(&self) -> anyhow::Result<()> {
        termios::tcflush(self.descriptor.get_ref(), termios::FlushArg::TCIFLUSH)
            .context("discarding input typed while disconnected")
    }

    pub(super) fn dimensions() -> anyhow::Result<TerminalDimensions> {
        let (columns, rows) = crossterm::terminal::size().context("reading terminal size")?;
        TerminalDimensions::try_new(u32::from(columns), u32::from(rows))
            .context("reading nonzero terminal size")
    }
}

impl Drop for Tty {
    fn drop(&mut self) {
        let _ = termios::tcsetattr(self.descriptor.get_ref(), SetArg::TCSANOW, &self.original);
        let _ = self
            .descriptor
            .get_ref()
            .write_all(b"\x1b[?1049l\x1b[0m\x1b[?25h");
    }
}
