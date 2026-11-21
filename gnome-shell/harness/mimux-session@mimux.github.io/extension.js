// Readies the private headless shell that `session.sh` starts for the command it runs: it gives
// the seat a keyboard and a pointer, as a desktop has, since Mutter focuses no new window on a
// seat without them, and once the shell finished starting, it leaves the overview the shell opens
// at startup and writes "ready" to the file `MIMUX_SESSION_READY` names.
//
// It also serves `io.github.mimux.Session1` on GNOME Shell's bus connection, whose `Screenshot`
// writes what the monitor shows, in its device pixels, into a PNG file and answers with the
// focused window's buffer rectangle in logical pixels and its monitor's scale, so a command can
// find its window's pixels on the screen.
//
// Its client methods let a benchmark observe a process's window from inside the compositor, where
// a Wayland client cannot see another's frames: `WatchClient` starts recording the frames of the
// window a process opens next, as the times its surfaces committed damage, at most one per stage
// paint, and the first of them whose center pixel, read back from the stage after the paint,
// shows a given color. `PressKey` and `ReleaseKey` type on the seat's virtual keyboard. Times
// are GLib's monotonic clock, CLOCK_MONOTONIC, in microseconds.

import Clutter from "gi://Clutter";
import Gio from "gi://Gio";
import GLib from "gi://GLib";
import Shell from "gi://Shell";

import { Extension } from "resource:///org/gnome/shell/extensions/extension.js";
import * as Main from "resource:///org/gnome/shell/ui/main.js";

import { FrameRecord } from "./frames.js";

Gio._promisify(Shell.Screenshot.prototype, "screenshot");

const readyPath = GLib.getenv("MIMUX_SESSION_READY");

const SESSION_PATH = "/io/github/mimux/Session";
const SESSION_INTERFACE = `
<node>
  <interface name="io.github.mimux.Session1">
    <method name="Screenshot">
      <arg type="s" direction="in" name="path"/>
      <arg type="(dddd)" direction="out" name="window"/>
      <arg type="d" direction="out" name="scale"/>
    </method>
    <method name="WatchClient">
      <arg type="u" direction="in" name="pid"/>
      <arg type="ay" direction="in" name="marker"/>
    </method>
    <method name="ClientWindow">
      <arg type="u" direction="in" name="pid"/>
      <arg type="b" direction="out" name="shown"/>
      <arg type="b" direction="out" name="focused"/>
      <arg type="t" direction="out" name="first_frame_us"/>
      <arg type="t" direction="out" name="marker_us"/>
    </method>
    <method name="FocusClient">
      <arg type="u" direction="in" name="pid"/>
    </method>
    <method name="CountFrames">
      <arg type="u" direction="in" name="pid"/>
      <arg type="t" direction="in" name="from_us"/>
      <arg type="t" direction="in" name="to_us"/>
      <arg type="u" direction="out" name="frames"/>
    </method>
    <method name="NextFrame">
      <arg type="u" direction="in" name="pid"/>
      <arg type="t" direction="in" name="since_us"/>
      <arg type="u" direction="in" name="timeout_ms"/>
      <arg type="t" direction="out" name="frame_us"/>
    </method>
    <method name="PressKey">
      <arg type="u" direction="in" name="keyval"/>
      <arg type="t" direction="out" name="pressed_us"/>
    </method>
    <method name="ReleaseKey">
      <arg type="u" direction="in" name="keyval"/>
    </method>
  </interface>
</node>`;

class SessionService {
  async ScreenshotAsync([path], invocation) {
    try {
      const window = global.display.focus_window;
      if (window === null) {
        throw new Error("no window has focus");
      }
      const stream = Gio.File.new_for_path(path).replace(
        null,
        false,
        Gio.FileCreateFlags.NONE,
        null,
      );
      await new Shell.Screenshot().screenshot(false, stream);
      stream.close(null);
      const rect = window.get_buffer_rect();
      const scale = global.display.get_monitor_scale(window.get_monitor());
      invocation.return_value(
        new GLib.Variant("((dddd)d)", [
          [rect.x, rect.y, rect.width, rect.height],
          scale,
        ]),
      );
    } catch (error) {
      invocation.return_error_literal(
        Gio.DBusError,
        Gio.DBusError.FAILED,
        `${error}`,
      );
    }
  }

  WatchClient(pid, marker) {
    const windows = global.display.list_all_windows();
    if (windows.some((window) => window.get_pid() === pid)) {
      throw new Error(`process ${pid} has a window already`);
    }
    if (marker.length !== 0 && marker.length !== 3) {
      throw new Error("the marker is a red, green, and blue byte, or none");
    }
    clients.set(pid, new ClientWatch(marker.length === 3 ? [...marker] : null));
  }

  ClientWindow(pid) {
    const client = clients.get(pid);
    if (client === undefined || client.window === null) {
      return [false, false, 0, 0];
    }
    return [
      client.firstFrameUs !== 0,
      global.display.focus_window === client.window,
      client.firstFrameUs,
      client.markerUs,
    ];
  }

  FocusClient(pid) {
    const { window } = watchedClient(pid);
    if (window === null) {
      throw new Error(`process ${pid} has no window`);
    }
    window.activate(global.get_current_time());
  }

  CountFrames(pid, fromUs, toUs) {
    return watchedClient(pid).frames.count(fromUs, toUs);
  }

  NextFrameAsync([pid, sinceUs, timeoutMs], invocation) {
    try {
      const client = watchedClient(pid);
      const recorded = client.frames.since(sinceUs);
      if (recorded !== 0) {
        invocation.return_value(new GLib.Variant("(t)", [recorded]));
        return;
      }
      const waiter = { sinceUs, resolve: null };
      const timeout = GLib.timeout_add(GLib.PRIORITY_DEFAULT, timeoutMs, () => {
        client.waiters = client.waiters.filter((other) => other !== waiter);
        invocation.return_value(new GLib.Variant("(t)", [0]));
        return GLib.SOURCE_REMOVE;
      });
      waiter.resolve = (frameUs) => {
        GLib.source_remove(timeout);
        invocation.return_value(new GLib.Variant("(t)", [frameUs]));
      };
      client.waiters.push(waiter);
    } catch (error) {
      invocation.return_error_literal(
        Gio.DBusError,
        Gio.DBusError.FAILED,
        `${error}`,
      );
    }
  }

  PressKey(keyval) {
    const pressedUs = GLib.get_monotonic_time();
    keyboard().notify_keyval(pressedUs, keyval, Clutter.KeyState.PRESSED);
    return pressedUs;
  }

  ReleaseKey(keyval) {
    keyboard().notify_keyval(
      GLib.get_monotonic_time(),
      keyval,
      Clutter.KeyState.RELEASED,
    );
  }
}

/** A process whose next window a benchmark observes; see the header. */
class ClientWatch {
  constructor(marker) {
    /** `[red, green, blue]`, or null when no frame's color is checked. */
    this.marker = marker;
    this.window = null;
    this.firstFrameUs = 0;
    this.markerUs = 0;
    this.frames = new FrameRecord();
    /** `{sinceUs, resolve}` for each NextFrame call waiting for a frame. */
    this.waiters = [];
  }

  damaged() {
    const nowUs = GLib.get_monotonic_time();
    if (!this.frames.damaged(nowUs)) {
      return;
    }
    const waiting = this.waiters;
    this.waiters = waiting.filter((waiter) => nowUs < waiter.sinceUs);
    for (const waiter of waiting) {
      if (nowUs >= waiter.sinceUs) {
        waiter.resolve(nowUs);
      }
    }
  }

  /** Reads the window's center after a paint that showed its damage, until it shows the marker. */
  painted() {
    const frameUs = this.frames.painted();
    if (
      frameUs === 0 ||
      this.marker === null ||
      this.markerUs !== 0 ||
      this.window === null
    ) {
      return;
    }
    const rect = this.window.get_frame_rect();
    const [red, green, blue] = this.marker;
    // Shell paints the 1x1 area as it is called, so the color is this paint's.
    new Shell.Screenshot().pick_color(
      rect.x + Math.floor(rect.width / 2),
      rect.y + Math.floor(rect.height / 2),
      (screenshot, result) => {
        try {
          const [, color] = screenshot.pick_color_finish(result);
          const shown =
            color.red === red && color.green === green && color.blue === blue;
          if (shown && (this.markerUs === 0 || frameUs < this.markerUs)) {
            this.markerUs = frameUs;
          }
        } catch (error) {
          console.error(`mimux-session: reading a window's color: ${error}`);
        }
      },
    );
  }
}

/** Watched clients by process id. */
const clients = new Map();

function watchedClient(pid) {
  const client = clients.get(pid);
  if (client === undefined) {
    throw new Error(`process ${pid} is not watched or its window closed`);
  }
  return client;
}

function windowCreated(window) {
  const client = clients.get(window.get_pid());
  // A client's further windows, such as a dialog, are not its terminal.
  if (client === undefined || client.window !== null) {
    return;
  }
  client.window = window;
  const actor = window.get_compositor_private();
  // The shell draws the first frame after its commit, which the first frame's time names.
  actor.connect("first-frame", () => {
    client.firstFrameUs = client.frames.since(0) || GLib.get_monotonic_time();
  });
  actor.connect("damaged", () => client.damaged());
  window.connect("unmanaged", () => {
    for (const waiter of client.waiters) {
      waiter.resolve(0);
    }
    if (clients.get(window.get_pid()) === client) {
      clients.delete(window.get_pid());
    }
  });
}

function watchClients() {
  global.display.connect("window-created", (_display, window) =>
    windowCreated(window),
  );
  global.stage.connect("after-paint", () => {
    for (const client of clients.values()) {
      client.painted();
    }
  });
}

function keyboard() {
  return devices.find(
    (device) =>
      device.get_device_type() === Clutter.InputDeviceType.KEYBOARD_DEVICE,
  );
}

/** Kept for the session's life: an exported object goes away with its last reference. */
const services = [];

function exportService() {
  const service = Gio.DBusExportedObject.wrapJSObject(
    SESSION_INTERFACE,
    new SessionService(),
  );
  service.export(Gio.DBus.session, SESSION_PATH);
  services.push(service);
}

/** Kept for the session's life: a device goes away with its last reference. */
const devices = [];

function addInputDevices() {
  const seat = global.stage.context.get_backend().get_default_seat();
  devices.push(
    seat.create_virtual_device(Clutter.InputDeviceType.KEYBOARD_DEVICE),
    seat.create_virtual_device(Clutter.InputDeviceType.POINTER_DEVICE),
  );
}

function startupComplete() {
  if (!Main.layoutManager._startingUp) {
    return Promise.resolve();
  }
  return new Promise((resolve) => {
    const id = Main.layoutManager.connect("startup-complete", () => {
      Main.layoutManager.disconnect(id);
      resolve();
    });
  });
}

function overviewHidden() {
  Main.overview.hide();
  if (!Main.overview.visible) {
    return Promise.resolve();
  }
  return new Promise((resolve) => {
    const id = Main.overview.connect("hidden", () => {
      Main.overview.disconnect(id);
      resolve();
    });
  });
}

/** GNOME Shell re-enables every extension loaded after one it disables, so this runs once. */
let started = false;

export default class MimuxSession extends Extension {
  enable() {
    if (started || readyPath === null) {
      return;
    }
    started = true;
    addInputDevices();
    exportService();
    watchClients();
    startupComplete()
      .then(overviewHidden)
      .then(() => GLib.file_set_contents(readyPath, "ready"))
      .catch((error) =>
        GLib.file_set_contents(readyPath, `error: ${error}\n${error.stack}`),
      );
  }

  disable() {}
}
