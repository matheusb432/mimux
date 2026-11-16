// Readies the private headless shell that `session.sh` starts for the command it runs: it gives
// the seat a keyboard and a pointer, as a desktop has, since Mutter focuses no new window on a
// seat without them, and once the shell finished starting, it leaves the overview the shell opens
// at startup and writes "ready" to the file `MIMUX_SESSION_READY` names.
//
// It also serves `io.github.mimux.Session1` on GNOME Shell's bus connection, whose `Screenshot`
// writes what the monitor shows, in its device pixels, into a PNG file and answers with the
// focused window's buffer rectangle in logical pixels and its monitor's scale, so a command can
// find its window's pixels on the screen.

import Clutter from "gi://Clutter";
import Gio from "gi://Gio";
import GLib from "gi://GLib";
import Shell from "gi://Shell";

import { Extension } from "resource:///org/gnome/shell/extensions/extension.js";
import * as Main from "resource:///org/gnome/shell/ui/main.js";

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
    startupComplete()
      .then(overviewHidden)
      .then(() => GLib.file_set_contents(readyPath, "ready"))
      .catch((error) =>
        GLib.file_set_contents(readyPath, `error: ${error}\n${error.stack}`),
      );
  }

  disable() {}
}
