// Plugs a virtual monitor into the private headless GNOME Shell until this process ends, as a
// monitor that can be switched off: virtual-monitor.js WxH. Mutter creates the monitor for a
// screen cast of a virtual stream once a consumer takes its frames, and removes it once the
// client that created the session leaves the bus.

import Gio from "gi://Gio";
import GLib from "gi://GLib";
import GLibUnix from "gi://GLibUnix";

const SCREEN_CAST_NAME = "org.gnome.Mutter.ScreenCast";
const SESSION_INTERFACE = "org.gnome.Mutter.ScreenCast.Session";
const STREAM_INTERFACE = "org.gnome.Mutter.ScreenCast.Stream";
const CALL_TIMEOUT_MS = 5000;
const NAME_WAIT_MS = 30_000;

const [size] = ARGV;
const [width, height] = (size ?? "").split("x").map(Number);
if (!(width > 0 && height > 0)) {
  printerr("usage: virtual-monitor.js WxH");
  imports.system.exit(2);
}

const bus = Gio.DBus.session;
const loop = new GLib.MainLoop(null, false);
let encoder = null;

function call(path, iface, method, parameters, replyType) {
  return bus
    .call_sync(
      SCREEN_CAST_NAME,
      path,
      iface,
      method,
      parameters,
      replyType ? new GLib.VariantType(replyType) : null,
      Gio.DBusCallFlags.NONE,
      CALL_TIMEOUT_MS,
      null,
    )
    ?.deepUnpack();
}

function start() {
  const [session] = call(
    "/org/gnome/Mutter/ScreenCast",
    "org.gnome.Mutter.ScreenCast",
    "CreateSession",
    new GLib.Variant("(a{sv})", [{}]),
    "(o)",
  );
  const [stream] = call(
    session,
    SESSION_INTERFACE,
    "RecordVirtual",
    new GLib.Variant("(a{sv})", [{}]),
    "(o)",
  );
  bus.signal_subscribe(
    SCREEN_CAST_NAME,
    STREAM_INTERFACE,
    "PipeWireStreamAdded",
    stream,
    null,
    Gio.DBusSignalFlags.NONE,
    (_connection, _sender, _path, _iface, _signal, parameters) => {
      const [node] = parameters.deepUnpack();
      encoder = Gio.Subprocess.new(
        [
          "gst-launch-1.0",
          "-q",
          "pipewiresrc",
          `path=${node}`,
          "!",
          `video/x-raw,width=${width},height=${height}`,
          "!",
          "fakesink",
        ],
        Gio.SubprocessFlags.NONE,
      );
      encoder.wait_async(null, () => loop.quit());
    },
  );
  call(session, SESSION_INTERFACE, "Start", null, null);
}

const watch = Gio.bus_watch_name(
  Gio.BusType.SESSION,
  SCREEN_CAST_NAME,
  Gio.BusNameWatcherFlags.NONE,
  () => {
    Gio.bus_unwatch_name(watch);
    try {
      start();
    } catch (error) {
      printerr(`could not plug the virtual monitor: ${error}`);
      loop.quit();
    }
  },
  null,
);
GLib.timeout_add(GLib.PRIORITY_DEFAULT, NAME_WAIT_MS, () => {
  if (encoder === null) {
    printerr("Mutter's screen cast did not appear");
    loop.quit();
  }
  return GLib.SOURCE_REMOVE;
});
for (const signal of [1, 2, 15]) {
  GLibUnix.signal_add(GLib.PRIORITY_DEFAULT, signal, () => {
    loop.quit();
    return GLib.SOURCE_REMOVE;
  });
}
loop.run();
encoder?.force_exit();
