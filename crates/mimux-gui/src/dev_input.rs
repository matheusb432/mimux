//! Pointer and keyboard input the `mimux-gui dev-*` scenes emulate as a person would, through
//! libei on the remote desktop of the GNOME Shell their Wayland display belongs to: the private
//! headless one `gnome-shell/harness/session.sh` starts, where `just gui` runs the scenes.
//!
//! A Wayland window cannot learn where it lies on the monitor, while libei's pointer moves to
//! monitor positions, so connecting moves the pointer to the monitor's middle, which the session
//! places the window over, and reads where the window saw it. The scenes then aim at points on
//! their window's surface. A thread of its own speaks libei, so the window's main loop keeps
//! taking the events it sends.

use std::{
    cell::Cell,
    os::{fd::OwnedFd, unix::net::UnixStream},
    rc::Rc,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

use anyhow::Context as _;
use gtk4::{gdk, gio, glib, prelude::*};
use reis::{
    ei,
    event::{DeviceCapability, EiEvent, EiEventConverter},
    handshake::EiHandshaker,
};
use tokio::sync::oneshot;

const REMOTE_DESKTOP_NAME: &str = "org.gnome.Mutter.RemoteDesktop";
const REMOTE_DESKTOP_PATH: &str = "/org/gnome/Mutter/RemoteDesktop";
const REMOTE_DESKTOP_INTERFACE: &str = "org.gnome.Mutter.RemoteDesktop";
const REMOTE_DESKTOP_SESSION_INTERFACE: &str = "org.gnome.Mutter.RemoteDesktop.Session";
const DBUS_CALL_TIMEOUT_MS: i32 = 5_000;
/// Bounds connecting: the remote desktop session, the libei handshake, and its devices.
const CONNECT_WAIT_MAX: Duration = Duration::from_secs(10);
/// Bounds the wait for the window to see the pointer that finds it.
const LOCATE_WAIT_MAX: Duration = Duration::from_secs(5);
/// Lets a pointer motion reach the window before the next one.
const LOCATE_STEP_WAIT: Duration = Duration::from_millis(100);
/// Bounds a script's run beyond the waits it asks for.
const PLAY_SLACK_MAX: Duration = Duration::from_secs(10);
/// How long the pointer rests before a click.
const CLICK_REST: Duration = Duration::from_millis(100);
/// How often the libei thread reads the connection while it waits.
const POLL_INTERVAL: Duration = Duration::from_millis(5);
/// A key held as briefly as a quick tap holds it.
const TAP_HOLD: Duration = Duration::from_millis(20);
/// Linux's `BTN_LEFT`.
const BUTTON_LEFT_CODE: u32 = 0x110;

/// A key the scenes tap.
#[derive(Clone, Copy, Debug)]
pub(crate) enum EmulatedKey {
    Escape,
}

impl EmulatedKey {
    /// The key's Linux input event code, which libei keyboards send.
    const fn evdev_code(self) -> u32 {
        match self {
            Self::Escape => 1,
        }
    }
}

/// A point on the window's surface, in its logical pixels, where the scenes aim.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SurfacePoint {
    pub(crate) x: f64,
    pub(crate) y: f64,
}

/// A point on the monitors, in logical pixels, where libei's pointer moves.
#[derive(Clone, Copy, Debug, PartialEq)]
struct MonitorPoint {
    x: f64,
    y: f64,
}

/// One step of what the pointer and keyboard do, aiming at `Point`s.
#[derive(Clone, Copy, Debug)]
pub(crate) enum InputStep<Point = SurfacePoint> {
    MoveTo(Point),
    Wait(Duration),
    /// Presses the pointer's left button.
    Press,
    /// Releases the pointer's left button.
    Release,
    Tap(EmulatedKey),
}

impl InputStep {
    pub(crate) const fn move_to(x: f64, y: f64) -> Self {
        Self::MoveTo(SurfacePoint { x, y })
    }

    /// Moves to (`x`, `y`), waits a moment, and clicks there with the left button.
    pub(crate) const fn click_at(x: f64, y: f64) -> [Self; 4] {
        [
            Self::move_to(x, y),
            Self::Wait(CLICK_REST),
            Self::Press,
            Self::Release,
        ]
    }
}

impl<Point> InputStep<Point> {
    fn aiming_at<Other>(self, at: impl FnOnce(Point) -> Other) -> InputStep<Other> {
        match self {
            Self::MoveTo(point) => InputStep::MoveTo(at(point)),
            Self::Wait(duration) => InputStep::Wait(duration),
            Self::Press => InputStep::Press,
            Self::Release => InputStep::Release,
            Self::Tap(key) => InputStep::Tap(key),
        }
    }

    /// How long the step takes, beyond sending it.
    const fn duration(&self) -> Duration {
        match self {
            Self::Wait(duration) => *duration,
            Self::Tap(_) => TAP_HOLD,
            Self::MoveTo(_) | Self::Press | Self::Release => Duration::ZERO,
        }
    }
}

struct PlayRequest {
    steps: Vec<InputStep<MonitorPoint>>,
    played: oneshot::Sender<anyhow::Result<()>>,
}

/// The thread that speaks libei, playing what it is asked to until its handle drops.
struct EiThread {
    requests: mpsc::Sender<PlayRequest>,
}

impl EiThread {
    /// Starts the thread and returns it with the middle of the monitor once it connected.
    async fn start() -> anyhow::Result<(Self, MonitorPoint)> {
        let (connected_sender, connected) = oneshot::channel();
        let (requests, request_receiver) = mpsc::channel();
        thread::Builder::new()
            .name("mimux-dev-input".to_owned())
            .spawn(move || match EiClient::connect() {
                Ok(client) => {
                    if connected_sender.send(Ok(client.monitor_middle())).is_ok() {
                        client.serve(&request_receiver);
                    }
                }
                Err(error) => {
                    let _ = connected_sender.send(Err(error));
                }
            })
            .context("starting the emulated input's thread")?;
        let monitor_middle =
            glib::future_with_timeout(CONNECT_WAIT_MAX + PLAY_SLACK_MAX, connected)
                .await
                .context("timed out connecting to the remote desktop")?
                .context("the emulated input's thread ended")??;
        Ok((Self { requests }, monitor_middle))
    }

    async fn play(&self, steps: Vec<InputStep<MonitorPoint>>) -> anyhow::Result<()> {
        let duration: Duration = steps.iter().map(InputStep::duration).sum();
        let (played_sender, played) = oneshot::channel();
        self.requests
            .send(PlayRequest {
                steps,
                played: played_sender,
            })
            .ok()
            .context("the emulated input's thread ended")?;
        glib::future_with_timeout(duration + PLAY_SLACK_MAX, played)
            .await
            .context("timed out playing emulated input")?
            .context("the emulated input's thread ended")?
    }
}

/// The emulated pointer and keyboard of one window.
pub(crate) struct EmulatedInput {
    thread: EiThread,
    /// Where the window's surface begins on the monitors.
    surface_origin: MonitorPoint,
}

impl EmulatedInput {
    /// Connects to the remote desktop of `window`'s session and finds where `window` lies, which
    /// moves the pointer onto it.
    pub(crate) async fn connect(window: &impl IsA<gtk4::Window>) -> anyhow::Result<Self> {
        let (thread, monitor_middle) = EiThread::start().await?;
        let surface_origin = locate(&thread, window.upcast_ref(), monitor_middle).await?;
        Ok(Self {
            thread,
            surface_origin,
        })
    }

    /// Plays `steps` and waits for them to end.
    pub(crate) async fn play(
        &self,
        steps: impl IntoIterator<Item = InputStep>,
    ) -> anyhow::Result<()> {
        let MonitorPoint {
            x: origin_x,
            y: origin_y,
        } = self.surface_origin;
        let steps = steps
            .into_iter()
            .map(|step| {
                step.aiming_at(|SurfacePoint { x, y }| MonitorPoint {
                    x: origin_x + x,
                    y: origin_y + y,
                })
            })
            .collect();
        self.thread.play(steps).await
    }
}

/// Moves the pointer to `monitor_middle`, which the session places `window` over, and returns
/// where `window`'s surface begins on the monitors, from where it last saw the pointer.
async fn locate(
    thread: &EiThread,
    window: &gtk4::Window,
    monitor_middle: MonitorPoint,
) -> anyhow::Result<MonitorPoint> {
    let seen: Rc<Cell<Option<SeenPointer>>> = Rc::default();
    let events = gtk4::EventControllerLegacy::new();
    events.set_propagation_phase(gtk4::PropagationPhase::Capture);
    events.connect_event({
        let seen = Rc::clone(&seen);
        move |_, event| {
            if matches!(
                event.event_type(),
                gdk::EventType::MotionNotify | gdk::EventType::EnterNotify
            ) && let Some((x, y)) = event.position()
            {
                seen.set(Some(SeenPointer {
                    position: SurfacePoint { x, y },
                    at: Instant::now(),
                }));
            }
            glib::Propagation::Proceed
        }
    });
    window.add_controller(events.clone());
    let MonitorPoint { x, y } = monitor_middle;
    // The pointer may already rest at the middle, where a move to it moves nothing.
    let played = thread
        .play(vec![
            InputStep::MoveTo(MonitorPoint {
                x: x - 1.0,
                y: y - 1.0,
            }),
            InputStep::Wait(LOCATE_STEP_WAIT),
            InputStep::MoveTo(monitor_middle),
        ])
        .await;
    let deadline = Instant::now() + LOCATE_WAIT_MAX;
    while played.is_ok()
        && seen
            .get()
            .is_none_or(|seen| seen.at.elapsed() < LOCATE_STEP_WAIT)
        && Instant::now() < deadline
    {
        glib::timeout_future(POLL_INTERVAL).await;
    }
    window.remove_controller(&events);
    played?;
    let seen = seen
        .get()
        .context(
            "the window did not see the pointer at the monitor's middle, where the session \
             places windows",
        )?
        .position;
    // Mutter places windows on whole logical pixels.
    Ok(MonitorPoint {
        x: (x - seen.x).round(),
        y: (y - seen.y).round(),
    })
}

/// Where the window last saw the pointer, and when.
#[derive(Clone, Copy)]
struct SeenPointer {
    position: SurfacePoint,
    at: Instant,
}

/// A libei sender with an absolute pointer and a keyboard on Mutter's remote desktop.
struct EiClient {
    context: ei::Context,
    converter: EiEventConverter,
    pointer: reis::event::Device,
    keyboard: reis::event::Device,
}

impl EiClient {
    fn connect() -> anyhow::Result<Self> {
        let deadline = Instant::now() + CONNECT_WAIT_MAX;
        let socket = remote_desktop_socket().context("starting a remote desktop session")?;
        let context = ei::Context::new(UnixStream::from(socket))
            .context("opening the remote desktop's libei socket")?;
        let mut handshaker =
            EiHandshaker::new("mimux-gui dev scene", ei::handshake::ContextType::Sender);
        let handshake = loop {
            if let Some(handshake) = pending_handshake(&context, &mut handshaker)? {
                break handshake;
            }
            read_until(&context, deadline).context("waiting for libei's handshake")?;
        };
        let mut converter = EiEventConverter::new(&context, handshake);
        let mut offered = OfferedDevices::default();
        let (pointer, keyboard) = loop {
            while let Some(event) = context.pending_event() {
                converter
                    .handle_event(request(event)?)
                    .context("reading libei's events")?;
            }
            while let Some(event) = converter.next_event() {
                offered.take(&context, event)?;
            }
            if let Some(devices) = offered.resumed() {
                break devices;
            }
            read_until(&context, deadline).context("waiting for libei's devices")?;
        };
        let serial = converter.connection().serial();
        for (sequence, device) in [&pointer, &keyboard].into_iter().enumerate() {
            device
                .device()
                .start_emulating(serial, u32::try_from(sequence)?);
        }
        context.flush().context("starting libei's devices")?;
        Ok(Self {
            context,
            converter,
            pointer,
            keyboard,
        })
    }

    /// The middle of the pointer's first region, the first monitor's.
    fn monitor_middle(&self) -> MonitorPoint {
        self.pointer
            .regions()
            .first()
            .map_or(MonitorPoint { x: 0.0, y: 0.0 }, |region| MonitorPoint {
                x: f64::from(region.x) + f64::from(region.width) / 2.0,
                y: f64::from(region.y) + f64::from(region.height) / 2.0,
            })
    }

    /// Plays each request as it comes, until the window drops its input or the compositor
    /// closes the connection.
    fn serve(mut self, requests: &mpsc::Receiver<PlayRequest>) {
        loop {
            let served = match requests.recv_timeout(POLL_INTERVAL) {
                Ok(PlayRequest { steps, played }) => {
                    // The window stopped waiting only once it gave up on the steps.
                    let _ = played.send(self.play(&steps));
                    Ok(())
                }
                Err(mpsc::RecvTimeoutError::Timeout) => self.dispatch(),
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            };
            if served.is_err() {
                return;
            }
        }
    }

    fn play(&mut self, steps: &[InputStep<MonitorPoint>]) -> anyhow::Result<()> {
        for step in steps {
            match *step {
                InputStep::MoveTo(MonitorPoint { x, y }) => {
                    let pointer = self
                        .pointer
                        .interface::<ei::PointerAbsolute>()
                        .context("the pointer has no absolute motion")?;
                    #[expect(
                        clippy::cast_possible_truncation,
                        reason = "libei carries positions in single precision"
                    )]
                    pointer.motion_absolute(x as f32, y as f32);
                    self.frame(&self.pointer)?;
                }
                InputStep::Wait(duration) => thread::sleep(duration),
                InputStep::Press => self.button(ei::button::ButtonState::Press)?,
                InputStep::Release => self.button(ei::button::ButtonState::Released)?,
                InputStep::Tap(key) => {
                    let keyboard = self
                        .keyboard
                        .interface::<ei::Keyboard>()
                        .context("the keyboard has no keys")?;
                    keyboard.key(key.evdev_code(), ei::keyboard::KeyState::Press);
                    self.frame(&self.keyboard)?;
                    thread::sleep(TAP_HOLD);
                    keyboard.key(key.evdev_code(), ei::keyboard::KeyState::Released);
                    self.frame(&self.keyboard)?;
                }
            }
            self.dispatch()?;
        }
        Ok(())
    }

    fn button(&self, state: ei::button::ButtonState) -> anyhow::Result<()> {
        self.pointer
            .interface::<ei::Button>()
            .context("the pointer has no buttons")?
            .button(BUTTON_LEFT_CODE, state);
        self.frame(&self.pointer)
    }

    /// Ends the events sent on `device` since its last frame, and sends them.
    fn frame(&self, device: &reis::event::Device) -> anyhow::Result<()> {
        let timestamp_us = u64::try_from(glib::monotonic_time()).unwrap_or_default();
        device
            .device()
            .frame(self.converter.connection().serial(), timestamp_us);
        self.context.flush().context("sending emulated input")
    }

    /// Reads what the compositor sent, such as its pings, without waiting.
    fn dispatch(&mut self) -> anyhow::Result<()> {
        self.context.read().context("reading libei's connection")?;
        while let Some(event) = self.context.pending_event() {
            self.converter
                .handle_event(request(event)?)
                .context("reading libei's events")?;
        }
        while self.converter.next_event().is_some() {}
        self.context.flush().context("answering libei")
    }
}

/// The devices libei offered, as they came.
#[derive(Default)]
struct OfferedDevices {
    pointer: Option<reis::event::Device>,
    keyboard: Option<reis::event::Device>,
    resumed: Vec<reis::event::Device>,
}

impl OfferedDevices {
    /// Binds the seat to an absolute pointer with buttons and a keyboard, and follows the devices
    /// it offers.
    fn take(&mut self, context: &ei::Context, event: EiEvent) -> anyhow::Result<()> {
        match event {
            EiEvent::SeatAdded(added) => {
                added.seat.bind_capabilities(
                    DeviceCapability::PointerAbsolute
                        | DeviceCapability::Button
                        | DeviceCapability::Keyboard,
                );
                context.flush().context("binding libei's seat")?;
            }
            EiEvent::DeviceAdded(added) => {
                let device = added.device;
                if device.has_capability(DeviceCapability::PointerAbsolute)
                    && device.has_capability(DeviceCapability::Button)
                    && !device.regions().is_empty()
                {
                    self.pointer = Some(device);
                } else if device.has_capability(DeviceCapability::Keyboard) {
                    self.keyboard = Some(device);
                }
            }
            EiEvent::DeviceResumed(resumed) => self.resumed.push(resumed.device),
            _ => {}
        }
        Ok(())
    }

    /// The pointer and the keyboard, once both may send input.
    fn resumed(&self) -> Option<(reis::event::Device, reis::event::Device)> {
        let resumed = |device: &Option<reis::event::Device>| {
            device
                .clone()
                .filter(|device| self.resumed.contains(device))
        };
        Some((resumed(&self.pointer)?, resumed(&self.keyboard)?))
    }
}

/// The handshake's outcome, once the events `context` holds complete it.
fn pending_handshake(
    context: &ei::Context,
    handshaker: &mut EiHandshaker,
) -> anyhow::Result<Option<reis::handshake::HandshakeResp>> {
    while let Some(event) = context.pending_event() {
        if let Some(handshake) = handshaker
            .handle_event(request(event)?)
            .context("libei's handshake failed")?
        {
            return Ok(Some(handshake));
        }
    }
    Ok(None)
}

/// Reads `context` until it holds something or `deadline` passes.
fn read_until(context: &ei::Context, deadline: Instant) -> anyhow::Result<()> {
    loop {
        if context.read()? > 0 {
            return Ok(());
        }
        anyhow::ensure!(Instant::now() < deadline, "timed out");
        thread::sleep(POLL_INTERVAL);
    }
}

fn request<T>(event: reis::PendingRequestResult<T>) -> anyhow::Result<T> {
    match event {
        reis::PendingRequestResult::Request(request) => Ok(request),
        reis::PendingRequestResult::ParseError(error) => Err(anyhow::anyhow!(
            "libei sent a message it could not parse: {error}"
        )),
        reis::PendingRequestResult::InvalidObject(id) => {
            Err(anyhow::anyhow!("libei named an unknown object {id}"))
        }
    }
}

/// Starts a session on Mutter's remote desktop and returns its libei socket.
fn remote_desktop_socket() -> anyhow::Result<OwnedFd> {
    let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)?;
    let session = bus
        .call_sync(
            Some(REMOTE_DESKTOP_NAME),
            REMOTE_DESKTOP_PATH,
            REMOTE_DESKTOP_INTERFACE,
            "CreateSession",
            None,
            Some(glib::VariantTy::new("(o)")?),
            gio::DBusCallFlags::NONE,
            DBUS_CALL_TIMEOUT_MS,
            gio::Cancellable::NONE,
        )?
        .child_value(0)
        .get::<glib::variant::ObjectPath>()
        .context("the remote desktop named no session")?;
    bus.call_sync(
        Some(REMOTE_DESKTOP_NAME),
        session.as_str(),
        REMOTE_DESKTOP_SESSION_INTERFACE,
        "Start",
        None,
        None,
        gio::DBusCallFlags::NONE,
        DBUS_CALL_TIMEOUT_MS,
        gio::Cancellable::NONE,
    )?;
    let options = glib::VariantDict::new(None).end();
    let (reply, descriptors) = bus.call_with_unix_fd_list_sync(
        Some(REMOTE_DESKTOP_NAME),
        session.as_str(),
        REMOTE_DESKTOP_SESSION_INTERFACE,
        "ConnectToEIS",
        Some(&glib::Variant::tuple_from_iter([options])),
        Some(glib::VariantTy::new("(h)")?),
        gio::DBusCallFlags::NONE,
        DBUS_CALL_TIMEOUT_MS,
        gio::UnixFDList::NONE,
        gio::Cancellable::NONE,
    )?;
    let handle = reply
        .child_value(0)
        .get::<glib::variant::Handle>()
        .context("the remote desktop sent no socket")?;
    Ok(descriptors
        .context("the remote desktop sent no socket")?
        .get(handle.0)?)
}
