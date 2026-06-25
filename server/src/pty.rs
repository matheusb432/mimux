//! PTY plumbing shared by both ws handlers: open a pty, spawn the child on it,
//! and run a blocking thread that drains a `Vec<u8>` input channel into the
//! pty writer. The output reader is handed back to the caller, which either
//! forwards it to the websocket (terminal mode) or drains+discards it (rich
//! mode's input-sink pty). Teardown — kill the child, end the write thread — is
//! RAII via `Drop`, so it runs on every exit path including early returns.

use std::{
    io::Write,
    path::Path,
    sync::mpsc::{Sender, channel},
    thread::JoinHandle,
};

use portable_pty::{ChildKiller, CommandBuilder, MasterPty, PtySize, native_pty_system};

use crate::ChildSpec;

/// A 30x120 pty (the bridge default; the client resizes on connect).
fn default_size() -> PtySize {
    PtySize {
        rows: 30,
        cols: 120,
        pixel_width: 0,
        pixel_height: 0,
    }
}

/// A spawned child on a native pty. Holds the master (for resize), an input
/// channel feeding a blocking write thread, and a killer for `Drop` teardown.
/// The output reader is taken once via [`PtyProcess::take_reader`].
pub struct PtyProcess {
    master: Box<dyn MasterPty + Send>,
    input: Option<Sender<Vec<u8>>>,
    reader: Option<Box<dyn std::io::Read + Send>>,
    killer: Box<dyn ChildKiller + Send + Sync>,
    write_handle: Option<JoinHandle<()>>,
}

impl PtyProcess {
    /// Open a pty, spawn `spec` on it in `cwd`, and start the input write thread.
    ///
    /// # Errors
    ///
    /// Returns an error when the pty cannot be opened, the child cannot be
    /// spawned, or the reader/writer handles cannot be obtained.
    pub fn spawn(spec: &ChildSpec, cwd: &Path) -> anyhow::Result<Self> {
        let pair = native_pty_system().openpty(default_size())?;
        let mut cmd = CommandBuilder::new(&spec.program);
        for a in &spec.args {
            cmd.arg(a);
        }
        cmd.cwd(cwd);
        let child = pair.slave.spawn_command(cmd)?;
        drop(pair.slave); // so the pty signals EOF when the child exits

        let reader = pair.master.try_clone_reader()?;
        let writer = pair.master.take_writer()?;
        let killer = child.clone_killer();

        let (input, in_rx) = channel::<Vec<u8>>();
        let write_handle = std::thread::spawn(move || {
            let mut writer = writer;
            while let Ok(d) = in_rx.recv() {
                if writer.write_all(&d).is_err() {
                    break;
                }
                let _ = writer.flush();
            }
        });

        Ok(Self {
            master: pair.master,
            input: Some(input),
            reader: Some(reader),
            killer,
            write_handle: Some(write_handle),
        })
    }

    /// The input sink: bytes sent here are written to the pty by the write thread.
    /// Always present until `Drop`.
    pub fn input(&self) -> &Sender<Vec<u8>> {
        self.input.as_ref().expect("input sender lives until drop")
    }

    /// Take the output reader (once). The caller forwards or drains it.
    pub fn take_reader(&mut self) -> Option<Box<dyn std::io::Read + Send>> {
        self.reader.take()
    }

    /// Resize the pty to `cols`x`rows`.
    pub fn resize(&self, cols: u16, rows: u16) {
        let _ = self.master.resize(PtySize {
            rows,
            cols,
            pixel_width: 0,
            pixel_height: 0,
        });
    }
}

impl Drop for PtyProcess {
    fn drop(&mut self) {
        let _ = self.killer.kill();
        // Drop the sender so the write thread's recv loop ends, then join it.
        self.input.take();
        if let Some(h) = self.write_handle.take() {
            let _ = h.join();
        }
    }
}
