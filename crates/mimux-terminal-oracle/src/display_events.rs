//! X11 events on the private display: window maps, presented frames, and synthetic keys.
//!
//! The Damage extension reports a window's first change after each acknowledgement, so one
//! notification marks one presented frame of a terminal that redraws the whole surface.

use std::{
    collections::HashMap,
    mem::DropGuard,
    os::fd::AsFd as _,
    path::Path,
    process::{Child, Command},
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result, bail, ensure};
use mimux_terminal_engine::SurfaceLayout;
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use x11rb::{
    CURRENT_TIME, NONE,
    connection::Connection as _,
    protocol::{
        Event,
        damage::{self, ConnectionExt as _},
        xproto::{self, ConnectionExt as _},
        xtest::ConnectionExt as _,
    },
    rust_connection::RustConnection,
};

use crate::{
    bench::{BenchDisplay, BenchWindow, Observation},
    window::{PrivateDisplay, TerminalWindow, WindowId, spawn},
};

/// A connection that sees top-level windows appear and can watch and type into them.
pub struct DisplayEvents {
    display: PrivateDisplay,
    connection: RustConnection,
    root: xproto::Window,
}

/// Frames a window presents, from the moment [`DisplayEvents::watch_frames`] started.
pub struct FrameWatch {
    damage: damage::Damage,
}

/// The top-level windows a launch created, the first one that mapped, and the color its
/// program paints.
struct LaunchWatch {
    watches: HashMap<xproto::Window, damage::Damage>,
    mapped: Option<(xproto::Window, Duration)>,
    marker: OutputMarker,
}

/// An opaque color a launched program fills its terminal with, so the first frame whose center
/// shows it is the first frame with the program's output.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutputMarker {
    pub red: u8,
    pub green: u8,
    pub blue: u8,
}

/// When a launched terminal's window appeared, measured from just before its process started.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StartupTimes {
    pub window_mapped: Duration,
    pub output_shown: Duration,
}

impl DisplayEvents {
    pub fn connect(display: &PrivateDisplay) -> Result<Self> {
        let (connection, screen) =
            RustConnection::connect(None).context("connecting to the private display")?;
        let root = connection
            .setup()
            .roots
            .get(screen)
            .context("the display has no screen")?
            .root;
        connection
            .damage_query_version(1, 1)?
            .reply()
            .context("the display lacks the Damage extension")?;
        connection
            .xtest_get_version(2, 2)?
            .reply()
            .context("the display lacks the XTEST extension")?;
        connection
            .change_window_attributes(
                root,
                &xproto::ChangeWindowAttributesAux::new()
                    .event_mask(xproto::EventMask::SUBSTRUCTURE_NOTIFY),
            )?
            .check()
            .context("watching top-level windows")?;
        Ok(Self {
            display: display.clone(),
            connection,
            root,
        })
    }

    /// Starts `command`, whose program fills the terminal with `marker`, and waits until its
    /// top-level window maps and presents a frame showing the marker.
    ///
    /// Only the launched terminal runs on the private display, so the first top-level window
    /// that maps is its window.
    pub fn launch_timed(
        &mut self,
        command: &mut Command,
        log: &Path,
        marker: OutputMarker,
        timeout: Duration,
    ) -> Result<(TerminalWindow, StartupTimes)> {
        self.discard_queued_events()?;
        let started = Instant::now();
        let mut child = DropGuard::new(spawn(command, log)?, |mut child| {
            let _ = child.kill();
            let _ = child.wait();
        });
        let deadline = started + timeout;
        let launch = LaunchWatch {
            watches: HashMap::new(),
            mapped: None,
            marker,
        };
        let (window, times) = self
            .wait_for_output(launch, &mut child, started, deadline)
            .with_context(|| format!("launching the terminal; see {}", log.display()))?;
        Ok((
            TerminalWindow::adopt(DropGuard::dismiss(child), window),
            times,
        ))
    }

    fn wait_for_output(
        &mut self,
        mut launch: LaunchWatch,
        child: &mut Child,
        started: Instant,
        deadline: Instant,
    ) -> Result<(WindowId, StartupTimes)> {
        loop {
            if let Some(status) = child.try_wait()? {
                bail!("the terminal exited with {status} before showing its output");
            }
            let Some((event, received)) = self.next_event(deadline)? else {
                bail!("no terminal window showed the program's output in time");
            };
            if let Some(found) = self.observe_launch(&mut launch, &event, received - started)? {
                return Ok(found);
            }
        }
    }

    /// Advances a launch by one event, returning the window once a frame shows the marker.
    fn observe_launch(
        &mut self,
        launch: &mut LaunchWatch,
        event: &Event,
        since_start: Duration,
    ) -> Result<Option<(WindowId, StartupTimes)>> {
        match event {
            // Every new top-level window gets a watch before it can map, so no frame is missed.
            Event::CreateNotify(created) if created.parent == self.root => {
                let damage = self.connection.generate_id()?;
                self.connection.damage_create(
                    damage,
                    created.window,
                    damage::ReportLevel::NON_EMPTY,
                )?;
                self.connection.flush()?;
                launch.watches.insert(created.window, damage);
            }
            Event::MapNotify(map)
                if launch.mapped.is_none()
                    && !map.override_redirect
                    && launch.watches.contains_key(&map.window) =>
            {
                launch.mapped = Some((map.window, since_start));
            }
            Event::DamageNotify(notify) => {
                self.acknowledge(notify.damage)?;
                let Some((window, window_mapped)) = launch.mapped else {
                    return Ok(None);
                };
                if launch.watches.get(&window) != Some(&notify.damage) {
                    return Ok(None);
                }
                if !self.shows_color(window, notify.geometry, launch.marker)? {
                    return Ok(None);
                }
                for (_, damage) in launch.watches.drain() {
                    self.connection.damage_destroy(damage)?;
                }
                self.connection.flush()?;
                return Ok(Some((
                    WindowId(window),
                    StartupTimes {
                        window_mapped,
                        output_shown: since_start,
                    },
                )));
            }
            _ => {}
        }
        Ok(None)
    }

    /// Whether the center pixel of `window`, whose drawable spans `geometry`, is `marker`.
    fn shows_color(
        &self,
        window: xproto::Window,
        geometry: xproto::Rectangle,
        marker: OutputMarker,
    ) -> Result<bool> {
        let image = self
            .connection
            .get_image(
                xproto::ImageFormat::Z_PIXMAP,
                window,
                i16::try_from(geometry.width / 2)?,
                i16::try_from(geometry.height / 2)?,
                1,
                1,
                u32::MAX,
            )?
            .reply()
            .context("reading the window's center pixel")?;
        let bytes: [u8; 4] = image
            .data
            .get(..4)
            .and_then(|bytes| bytes.try_into().ok())
            .context("the window image has no 32-bit pixel")?;
        let pixel = if self.connection.setup().image_byte_order == xproto::ImageOrder::LSB_FIRST {
            u32::from_le_bytes(bytes)
        } else {
            u32::from_be_bytes(bytes)
        };
        let [_, red, green, blue] = pixel.to_be_bytes();
        Ok(OutputMarker { red, green, blue } == marker)
    }

    /// Reports `window`'s frames from now on.
    pub fn watch_frames(&mut self, window: WindowId) -> Result<FrameWatch> {
        let damage = self.connection.generate_id()?;
        self.connection
            .damage_create(damage, window.0, damage::ReportLevel::NON_EMPTY)?
            .check()
            .context("watching the window's frames")?;
        // Creating the watch reports the window's existing contents once.
        self.discard_events(Duration::from_millis(100))?;
        Ok(FrameWatch { damage })
    }

    /// Waits until the watched window presents its next frame, returning when it arrived.
    pub fn next_frame(&mut self, watch: &FrameWatch, deadline: Instant) -> Result<Option<Instant>> {
        while let Some((event, received)) = self.next_event(deadline)? {
            let Event::DamageNotify(notify) = event else {
                continue;
            };
            self.acknowledge(notify.damage)?;
            if notify.damage == watch.damage {
                return Ok(Some(received));
            }
        }
        Ok(None)
    }

    /// Counts the watched window's frames during `window`.
    pub fn count_frames(&mut self, watch: &FrameWatch, window: Duration) -> Result<u64> {
        let deadline = Instant::now() + window;
        let mut frames = 0;
        while self.next_frame(watch, deadline)?.is_some() {
            frames += 1;
        }
        Ok(frames)
    }

    /// Handles and drops every event the server sent before this call, such as those about
    /// earlier launches' windows.
    fn discard_queued_events(&mut self) -> Result<()> {
        // The reply arrives after every event the server generated before the request.
        self.connection.get_input_focus()?.reply()?;
        while let Some(event) = self.connection.poll_for_event()? {
            if let Event::DamageNotify(notify) = event {
                self.acknowledge(notify.damage)?;
            }
        }
        Ok(())
    }

    /// Handles and drops the events that arrive during `window`.
    pub fn discard_events(&mut self, window: Duration) -> Result<()> {
        let deadline = Instant::now() + window;
        while let Some((event, _)) = self.next_event(deadline)? {
            if let Event::DamageNotify(notify) = event {
                self.acknowledge(notify.damage)?;
            }
        }
        Ok(())
    }

    /// Finds the key that types `keysym` in the display's keyboard map.
    pub fn keycode(&self, keysym: u32) -> Result<u8> {
        let setup = self.connection.setup();
        let (first, last) = (setup.min_keycode, setup.max_keycode);
        let mapping = self
            .connection
            .get_keyboard_mapping(first, last - first + 1)?
            .reply()?;
        let per_keycode = usize::from(mapping.keysyms_per_keycode);
        ensure!(per_keycode > 0, "the keyboard map is empty");
        let index = mapping
            .keysyms
            .chunks(per_keycode)
            .position(|keysyms| keysyms.first() == Some(&keysym))
            .with_context(|| format!("no key types keysym {keysym:#x}"))?;
        Ok(first + u8::try_from(index)?)
    }

    /// Presses `keycode` on the focused window and returns when the press left this client.
    pub fn press_key(&self, keycode: u8) -> Result<Instant> {
        self.fake_key(xproto::KEY_PRESS_EVENT, keycode)?;
        Ok(Instant::now())
    }

    pub fn release_key(&self, keycode: u8) -> Result<()> {
        self.fake_key(xproto::KEY_RELEASE_EVENT, keycode)
    }

    fn fake_key(&self, kind: u8, keycode: u8) -> Result<()> {
        self.connection
            .xtest_fake_input(kind, keycode, CURRENT_TIME, self.root, 0, 0, 0)?
            .check()
            .context("sending a synthetic key")
    }

    /// Re-arms a damage notification, so the window's next change reports again.
    fn acknowledge(&self, damage: damage::Damage) -> Result<()> {
        self.connection.damage_subtract(damage, NONE, NONE)?;
        self.connection.flush()?;
        Ok(())
    }

    /// Returns the next event and when it arrived, or `None` once `deadline` passes, even
    /// while events keep arriving.
    fn next_event(&mut self, deadline: Instant) -> Result<Option<(Event, Instant)>> {
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Ok(None);
            }
            if let Some(event) = self.connection.poll_for_event()? {
                return Ok(Some((event, Instant::now())));
            }
            let timeout = Timespec {
                tv_sec: i64::try_from(remaining.as_secs())?,
                tv_nsec: i64::from(remaining.subsec_nanos()),
            };
            let stream = self.connection.stream().as_fd();
            poll(&mut [PollFd::new(&stream, PollFlags::IN)], Some(&timeout))
                .context("waiting for display events")?;
        }
    }
}

impl BenchWindow for TerminalWindow {
    fn pid(&self) -> u32 {
        TerminalWindow::pid(self)
    }

    fn ensure_running(&mut self) -> Result<()> {
        TerminalWindow::ensure_running(self)
    }
}

/// The oracle's Xvfb display, whose windows draw with Mesa's llvmpipe.
impl BenchDisplay for DisplayEvents {
    type Window = TerminalWindow;
    type FrameWatch = FrameWatch;

    fn environment(&self) -> String {
        "Xvfb private display with Mesa llvmpipe software GL in a bounded systemd scope".to_owned()
    }

    fn observation(&self) -> Observation {
        Observation {
            startup: "from just before spawning the process to the MapNotify of its first \
                      top-level window, and to the first Damage notification after which the \
                      window's center pixel shows the background the program erased the screen to",
            frames: "Damage notifications",
            key_press: "an XTEST key press",
            next_frame: "the window's next Damage notification",
        }
    }

    fn launch(&mut self, command: &mut Command, log: &Path) -> Result<TerminalWindow> {
        TerminalWindow::launch(&self.display, command, log)
    }

    fn launch_timed(
        &mut self,
        command: &mut Command,
        log: &Path,
        marker: OutputMarker,
        timeout: Duration,
    ) -> Result<(TerminalWindow, StartupTimes)> {
        DisplayEvents::launch_timed(self, command, log, marker, timeout)
    }

    fn focus(&mut self, window: &TerminalWindow, layout: SurfaceLayout) -> Result<()> {
        window.focus(layout)
    }

    fn watch_frames(&mut self, window: &TerminalWindow) -> Result<FrameWatch> {
        DisplayEvents::watch_frames(self, window.window())
    }

    fn count_frames(&mut self, watch: &FrameWatch, duration: Duration) -> Result<u64> {
        DisplayEvents::count_frames(self, watch, duration)
    }

    fn key_to_frame(&mut self, watch: &FrameWatch, timeout: Duration) -> Result<Option<Duration>> {
        let keycode = self.keycode(u32::from(b'a'))?;
        let pressed = self.press_key(keycode)?;
        let frame = self.next_frame(watch, pressed + timeout);
        let released = self.release_key(keycode);
        let frame = frame?;
        released?;
        Ok(frame.map(|frame| frame - pressed))
    }

    fn pause(&mut self, duration: Duration) -> Result<()> {
        self.discard_events(duration)
    }
}
