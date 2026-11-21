//! Drives pwf's terminal UIs in a pseudo-terminal and reads their screen through vt100.

use std::{
    fs,
    os::unix::fs::PermissionsExt as _,
    time::{Duration, Instant},
};

use expectrl::{Expect as _, session::OsSession};

/// The TUI wraps each frame in a synchronized update, which vt100 does not track.
const FRAME_BEGIN: &[u8] = b"\x1b[?2026h";
const FRAME_END: &[u8] = b"\x1b[?2026l";

pub struct Terminal {
    pub session: OsSession,
    pub parser: vt100::Parser,
    pub bytes_read: usize,
    /// A frame's writes can reach the PTY in several reads, and its upper rows can already
    /// match while its lower rows still show the previous frame.
    pub frame_open: bool,
    /// The end of the last read, which can hold the start of a split frame marker.
    frame_marker_tail: Vec<u8>,
    _tools: Option<tempfile::TempDir>,
}

impl Terminal {
    /// The TUI starts nvim in the background, so a command without its own `PATH` gets one
    /// whose nvim exits at once instead of the host editor and configuration.
    pub fn spawn(mut command: std::process::Command) -> Self {
        command.env("TERM", "xterm-256color");
        // Remembered view choices stay inside the fixture home.
        let home = command
            .get_envs()
            .find_map(|(key, value)| (key == "HOME").then_some(value).flatten())
            .map(std::path::PathBuf::from)
            .unwrap();
        command.env("XDG_STATE_HOME", home.join(".local/state"));
        let tools = command.get_envs().all(|(key, _)| key != "PATH").then(|| {
            let tools = tempfile::tempdir().unwrap();
            let nvim = tools.path().join("nvim");
            fs::write(&nvim, "#!/bin/sh\nexit 0\n").unwrap();
            fs::set_permissions(&nvim, fs::Permissions::from_mode(0o755)).unwrap();
            command.env(
                "PATH",
                format!(
                    "{}:{}",
                    tools.path().display(),
                    std::env::var("PATH").unwrap()
                ),
            );
            tools
        });
        let mut session = expectrl::Session::spawn(command).unwrap();
        session.set_expect_timeout(Some(Duration::from_secs(10)));
        session.get_process_mut().set_window_size(140, 40).unwrap();
        Self {
            session,
            parser: vt100::Parser::new(40, 140, 0),
            bytes_read: 0,
            frame_open: false,
            frame_marker_tail: Vec::new(),
            _tools: tools,
        }
    }

    pub fn send(&mut self, input: &str) {
        self.session.send(input).unwrap();
    }

    pub fn click(&mut self, text: &str) {
        self.expect(text);
        assert!(text.is_ascii());
        let text_width = u16::try_from(text.len()).unwrap();
        let screen = self.parser.screen();
        let (rows, columns) = screen.size();
        let (row, column) = (0..rows)
            .flat_map(|row| (0..columns).map(move |column| (row, column)))
            .find(|(row, column)| {
                screen.contents_between(
                    *row,
                    *column,
                    *row,
                    column.saturating_add(text_width).min(columns),
                ) == text
            })
            .unwrap();
        let (x, y) = (column + 1, row + 1);
        self.send(&format!("\x1b[<0;{x};{y}M\x1b[<0;{x};{y}m"));
    }

    pub fn expect(&mut self, text: &str) {
        let deadline = Instant::now() + Duration::from_secs(10);
        self.read_available().unwrap();
        while !(self.screen_shows(text) && !self.frame_open) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
            self.read_available().unwrap();
        }
        let screen = self.parser.screen().contents();
        assert!(
            screen.contains(text) && !self.frame_open,
            "Terminal did not finish a frame showing {text:?}:\n{screen}"
        );
    }

    pub fn expect_absent(&mut self, text: &str) {
        let deadline = Instant::now() + Duration::from_secs(10);
        self.read_available().unwrap();
        while (self.screen_shows(text) || self.frame_open) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
            self.read_available().unwrap();
        }
        let screen = self.parser.screen().contents();
        assert!(
            !screen.contains(text) && !self.frame_open,
            "Terminal did not finish a frame without {text:?}:\n{screen}"
        );
    }

    /// The colors of the first two cells of `text`, searched from `first_column`.
    pub fn foreground(&self, text: &str, first_column: u16) -> [vt100::Color; 2] {
        let screen = self.parser.screen();
        let (row, line) = screen
            .rows(first_column, screen.size().1 - first_column)
            .enumerate()
            .find(|(_, line)| line.contains(text))
            .unwrap();
        let row = u16::try_from(row).unwrap();
        let column =
            first_column + u16::try_from(line[..line.find(text).unwrap()].chars().count()).unwrap();
        [0, 1].map(|offset| screen.cell(row, column + offset).unwrap().fgcolor())
    }

    pub fn read_available(&mut self) -> anyhow::Result<()> {
        let mut bytes = [0; 8192];
        for _ in 0..256 {
            match self.session.try_read(&mut bytes) {
                Ok(0) => anyhow::bail!("Terminal closed: {}", self.parser.screen().contents()),
                Ok(count) => self.process_bytes(&bytes[..count]),
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => return Ok(()),
                Err(error) => return Err(error.into()),
            }
        }
        Ok(())
    }

    pub fn screen_shows(&self, text: &str) -> bool {
        self.parser.screen().contents().contains(text)
    }

    /// Waits until the TUI finishes a frame written after `bytes_before` had been read.
    pub fn expect_frame_after(&mut self, bytes_before: usize) {
        let deadline = Instant::now() + Duration::from_secs(10);
        self.read_available().unwrap();
        while (self.bytes_read == bytes_before || self.frame_open) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
            self.read_available().unwrap();
        }
        assert!(
            self.bytes_read > bytes_before && !self.frame_open,
            "Terminal did not finish a new frame:\n{}",
            self.parser.screen().contents()
        );
    }

    fn process_bytes(&mut self, bytes: &[u8]) {
        self.bytes_read += bytes.len();
        self.parser.process(bytes);
        let mut window = std::mem::take(&mut self.frame_marker_tail);
        window.extend_from_slice(bytes);
        let marker_last = |marker: &[u8]| {
            window
                .windows(marker.len())
                .rposition(|candidate| candidate == marker)
        };
        match (marker_last(FRAME_BEGIN), marker_last(FRAME_END)) {
            (Some(begin), end) => self.frame_open = end.is_none_or(|end| end < begin),
            (None, Some(_)) => self.frame_open = false,
            (None, None) => {}
        }
        let tail_start = window.len().saturating_sub(FRAME_BEGIN.len() - 1);
        self.frame_marker_tail = window.split_off(tail_start);
    }
}
