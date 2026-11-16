//! `mimux-gui dev-record`: records the private GNOME Shell's monitor through Mutter's screen cast
//! while a command runs, so a scene leaves a video of what it did.
//!
//! Mutter streams the monitor to the `PipeWire` that `gnome-shell/harness/session.sh --media`
//! starts, and `gst-launch-1.0` encodes the stream to `WebM`. Mutter ends a screen cast once the
//! client that created it leaves the bus, so this process holds the session until the command
//! exits.

use std::{
    path::Path,
    process::{Child, Command, ExitCode, Stdio},
    thread,
    time::{Duration, Instant},
};

use anyhow::Context as _;
use gtk4::{gio, glib, prelude::*};
use rustix::process::{Pid, Signal, kill_process};

use crate::invocation::DevRecordArguments;

const SCREEN_CAST_NAME: &str = "org.gnome.Mutter.ScreenCast";
const SCREEN_CAST_PATH: &str = "/org/gnome/Mutter/ScreenCast";
const SCREEN_CAST_INTERFACE: &str = "org.gnome.Mutter.ScreenCast";
const SESSION_INTERFACE: &str = "org.gnome.Mutter.ScreenCast.Session";
const STREAM_INTERFACE: &str = "org.gnome.Mutter.ScreenCast.Stream";
const DBUS_CALL_TIMEOUT_MS: i32 = 5_000;
/// Bounds the wait for Mutter to name the stream's `PipeWire` node.
const STREAM_WAIT_MAX: Duration = Duration::from_secs(10);
/// Bounds the wait for the encoder to finish its file after the command exits.
const ENCODER_FINISH_WAIT_MAX: Duration = Duration::from_secs(20);
const ENCODER_POLL_INTERVAL: Duration = Duration::from_millis(50);
/// Lets the encoder link to the stream before the command starts, so the video opens on its
/// first frames.
const ENCODER_START_WAIT: Duration = Duration::from_millis(500);
/// Mutter's `cursor-mode` that draws the pointer into the frames.
const CURSOR_MODE_EMBEDDED: u32 = 1;

pub(crate) fn run(arguments: DevRecordArguments) -> anyhow::Result<ExitCode> {
    let DevRecordArguments { output, command } = arguments;
    let mut words = command.into_iter();
    let program = words.next().context("dev-record needs a command to run")?;
    let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)
        .context("connecting to the session bus")?;
    let session = create_session(&bus)?;
    let recorded = (|| {
        let node = start_monitor_stream(&bus, &session)?;
        let mut encoder = start_encoder(node, &output)?;
        thread::sleep(ENCODER_START_WAIT);
        let status = Command::new(&program)
            .args(words)
            .status()
            .with_context(|| format!("running {}", program.to_string_lossy()));
        let finished = finish_encoder(&mut encoder);
        let status = status?;
        finished?;
        anyhow::Ok(status)
    })();
    if let Err(error) = call(&bus, &session, SESSION_INTERFACE, "Stop", None, None) {
        eprintln!("could not stop the screen cast: {error:#}");
    }
    let status = recorded?;
    eprintln!("recorded {}", output.display());
    Ok(if status.success() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

fn call(
    bus: &gio::DBusConnection,
    path: &str,
    interface: &str,
    method: &str,
    parameters: Option<&glib::Variant>,
    reply_type: Option<&glib::VariantTy>,
) -> anyhow::Result<glib::Variant> {
    bus.call_sync(
        Some(SCREEN_CAST_NAME),
        path,
        interface,
        method,
        parameters,
        reply_type,
        gio::DBusCallFlags::NONE,
        DBUS_CALL_TIMEOUT_MS,
        gio::Cancellable::NONE,
    )
    .with_context(|| format!("calling the screen cast's {method}"))
}

fn object_path(reply: &glib::Variant) -> anyhow::Result<String> {
    Ok(reply
        .child_value(0)
        .get::<glib::variant::ObjectPath>()
        .context("the screen cast named no object")?
        .as_str()
        .to_owned())
}

fn create_session(bus: &gio::DBusConnection) -> anyhow::Result<String> {
    let options = glib::VariantDict::new(None).end();
    let reply = call(
        bus,
        SCREEN_CAST_PATH,
        SCREEN_CAST_INTERFACE,
        "CreateSession",
        Some(&glib::Variant::tuple_from_iter([options])),
        Some(glib::VariantTy::new("(o)")?),
    )?;
    object_path(&reply)
}

/// Records the primary monitor and returns the `PipeWire` node Mutter streams it to.
fn start_monitor_stream(bus: &gio::DBusConnection, session: &str) -> anyhow::Result<u32> {
    let options = glib::VariantDict::new(None);
    options.insert("cursor-mode", CURSOR_MODE_EMBEDDED);
    let reply = call(
        bus,
        session,
        SESSION_INTERFACE,
        "RecordMonitor",
        Some(&glib::Variant::tuple_from_iter([
            "".to_variant(),
            options.end(),
        ])),
        Some(glib::VariantTy::new("(o)")?),
    )?;
    let stream = object_path(&reply)?;
    let context = glib::MainContext::default();
    let _acquired = context
        .acquire()
        .ok()
        .context("another thread holds the main context")?;
    let node = std::rc::Rc::new(std::cell::Cell::new(None));
    let subscription = bus.subscribe_to_signal(
        Some(SCREEN_CAST_NAME),
        Some(STREAM_INTERFACE),
        Some("PipeWireStreamAdded"),
        Some(&stream),
        None,
        gio::DBusSignalFlags::NONE,
        glib::clone!(
            #[strong]
            node,
            move |signal| node.set(signal.parameters.child_value(0).get::<u32>())
        ),
    );
    call(bus, session, SESSION_INTERFACE, "Start", None, None)?;
    let deadline = Instant::now() + STREAM_WAIT_MAX;
    while node.get().is_none() && Instant::now() < deadline {
        if !context.iteration(false) {
            thread::sleep(ENCODER_POLL_INTERVAL);
        }
    }
    drop(subscription);
    node.get()
        .context("Mutter named no PipeWire node for the monitor's stream")
}

fn start_encoder(node: u32, output: &Path) -> anyhow::Result<Child> {
    let location = output
        .to_str()
        .context("the video's path is not UTF-8, which gst-launch-1.0 needs")?;
    Command::new("gst-launch-1.0")
        .arg("-e")
        .arg("-q")
        // Mutter sends frames only when the monitor changes; repeating the last one each
        // second keeps a still stretch in the video.
        .args([
            "pipewiresrc",
            &format!("path={node}"),
            "do-timestamp=true",
            "keepalive-time=1000",
        ])
        .args(["!", "videoconvert", "!", "queue"])
        .args(["!", "vp8enc", "deadline=1", "cpu-used=8"])
        .args([
            "!",
            "webmmux",
            "!",
            "filesink",
            &format!("location={location}"),
        ])
        .stdin(Stdio::null())
        .spawn()
        .context("starting gst-launch-1.0 to encode the screen cast")
}

/// Ends the stream with an interrupt, which `-e` turns into end-of-stream so the file is
/// complete, and waits a bounded time for the encoder to exit.
fn finish_encoder(encoder: &mut Child) -> anyhow::Result<()> {
    let process = Pid::from_raw(i32::try_from(encoder.id())?).context("the encoder has no ID")?;
    kill_process(process, Signal::INT).context("interrupting the encoder")?;
    let deadline = Instant::now() + ENCODER_FINISH_WAIT_MAX;
    while Instant::now() < deadline {
        if let Some(status) = encoder.try_wait()? {
            anyhow::ensure!(status.success(), "the encoder failed: {status}");
            return Ok(());
        }
        thread::sleep(ENCODER_POLL_INTERVAL);
    }
    let _ = encoder.kill();
    let _ = encoder.wait();
    anyhow::bail!(
        "the encoder did not finish within {} seconds",
        ENCODER_FINISH_WAIT_MAX.as_secs()
    )
}
