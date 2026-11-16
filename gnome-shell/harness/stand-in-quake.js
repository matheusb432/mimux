// A stand-in for the quake, for the headless shell checks: a GTK 4 application named as the quake
// for MIMUX_STANDIN_PORT that serves `io.github.mimux.Quake1` as mimux-gui does, records the
// extension's calls, and takes the checks' requests on `io.github.mimux.QuakeStandIn`. With
// MIMUX_STANDIN_RECOVERY=1 it shows a window it never names, as mimux-gui's recovery window.

import Gdk from "gi://Gdk?version=4.0";
import Gio from "gi://Gio";
import GLib from "gi://GLib";
import Gtk from "gi://Gtk?version=4.0";

const port = GLib.getenv("MIMUX_STANDIN_PORT") ?? "7999";
const applicationId = `io.github.mimux.Gui.Quake.p${port}`;
const recovery = GLib.getenv("MIMUX_STANDIN_RECOVERY") === "1";
const background = ARGV.includes("--background");
/** How long the window waits after its name, longer than its path takes to reach Mimux Shell. */
const PRESENT_DELAY_MS = 300;

const QUAKE_XML = `<node><interface name="io.github.mimux.Quake1">
  <property name="Version" type="u" access="read"/>
  <property name="WindowPath" type="o" access="read"/>
  <property name="Placement" type="a{sv}" access="read"/>
  <property name="Pinned" type="b" access="read"/>
  <method name="ResizedTo"><arg type="a{sv}" direction="in"/></method>
  <method name="Summoned"><arg type="a{sv}" direction="in"/></method>
</interface></node>`;
const CONTROL_XML = `<node><interface name="io.github.mimux.QuakeStandIn">
  <method name="Calls"><arg type="s" direction="out"/></method>
  <method name="SetAutohide"><arg type="b" direction="in"/></method>
  <method name="SetPinned"><arg type="b" direction="in"/></method>
  <method name="OpenDialog"/>
  <method name="CloseDialog"/>
  <method name="Quit"/>
</interface></node>`;

const calls = [{ method: "Started", background }];
let windowPath = "/";
let autohide = false;
let pinned = false;
const sizes = {};
// The exported objects stay referenced: a collected wrapper unexports its interface.
let quakeObject = null;
let controlObject = null;
let dialog = null;

function placement() {
  const packed = {};
  for (const [connector, [width, height]] of Object.entries(sizes)) {
    packed[connector] = new GLib.Variant("(dd)", [width, height]);
  }
  return new GLib.Variant("a{sv}", {
    edge: new GLib.Variant("s", "right"),
    width: new GLib.Variant("d", 0.4),
    height: new GLib.Variant("d", 1),
    monitor: new GLib.Variant("s", "primary"),
    autohide: new GLib.Variant("b", autohide),
    "autohide-delay-ms": new GLib.Variant("u", 300),
    "slide-in-ms": new GLib.Variant("u", 180),
    "slide-out-ms": new GLib.Variant("u", 130),
    sizes: new GLib.Variant(
      "a{s(dd)}",
      Object.fromEntries(
        Object.entries(sizes).map(([connector, size]) => [connector, size]),
      ),
    ),
  });
}

function changed(name, value) {
  quakeObject.emit_property_changed(name, value);
  quakeObject.flush();
}

const quake = {
  get Version() {
    return 1;
  },
  get WindowPath() {
    return windowPath;
  },
  get Placement() {
    return placement().deepUnpack();
  },
  get Pinned() {
    return pinned;
  },
  ResizedTo(size) {
    const connector = size.connector.unpack();
    const entry = [size.width.unpack(), size.height.unpack()];
    calls.push({ method: "ResizedTo", connector, size: entry });
    sizes[connector] = entry;
    changed("Placement", placement());
  },
  Summoned(details) {
    calls.push({
      method: "Summoned",
      reason: details.reason?.unpack() ?? null,
    });
  },
};

const application = new Gtk.Application({ application_id: applicationId });
application.connect("startup", () => {
  const connection = application.get_dbus_connection();
  const path = application.get_dbus_object_path();
  quakeObject = Gio.DBusExportedObject.wrapJSObject(QUAKE_XML, quake);
  quakeObject.export(connection, path);
  controlObject = Gio.DBusExportedObject.wrapJSObject(CONTROL_XML, {
    Calls: () => JSON.stringify(calls),
    SetAutohide(enabled) {
      autohide = enabled;
      changed("Placement", placement());
    },
    SetPinned(enabled) {
      pinned = enabled;
      changed("Pinned", new GLib.Variant("b", pinned));
    },
    OpenDialog() {
      dialog = new Gtk.Window({
        title: "Stand-in dialog",
        transient_for: application.get_active_window(),
        modal: true,
        default_width: 300,
        default_height: 200,
      });
      dialog.present();
    },
    CloseDialog() {
      dialog?.destroy();
      dialog = null;
    },
    Quit() {
      application.quit();
    },
  });
  controlObject.export(connection, path);
});
application.connect("activate", () => {
  if (application.get_active_window()) {
    calls.push({ method: "Activated" });
    return;
  }
  const window = new Gtk.ApplicationWindow({
    application,
    title: recovery ? "Stand-in recovery" : "Stand-in quake",
    decorated: false,
    default_width: 640,
    default_height: 480,
  });
  const css = new Gtk.CssProvider();
  css.load_from_string(
    "window { background: #1d6b45; } label { color: white; font-size: 24px; }",
  );
  Gtk.StyleContext.add_provider_for_display(
    Gdk.Display.get_default(),
    css,
    Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION,
  );
  window.set_child(new Gtk.Label({ label: window.title }));
  window.connect("close-request", () => {
    printerr(`stand-in ${applicationId} window closes`);
    return false;
  });
  if (!recovery) {
    windowPath = `${application.get_dbus_object_path()}/window/${window.get_id()}`;
    changed("WindowPath", new GLib.Variant("o", windowPath));
  }
  // mimux-gui names its window well before its first frame maps it, so Mimux Shell reads the
  // path before GNOME Shell sees the window; presenting later keeps that order.
  GLib.timeout_add(GLib.PRIORITY_DEFAULT, PRESENT_DELAY_MS, () => {
    window.present();
    return GLib.SOURCE_REMOVE;
  });
});
application.connect("shutdown", () =>
  printerr(
    `stand-in ${applicationId} pid ${new Gio.Credentials().get_unix_pid()} exits`,
  ),
);
printerr(
  `stand-in ${applicationId} pid ${new Gio.Credentials().get_unix_pid()} starts background=${background}`,
);
application.run([]);
