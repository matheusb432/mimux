// A stand-in for the quake, for the headless shell checks: a GTK 4 application named as the quake
// for MIMUX_STANDIN_PORT that serves `io.github.mimux.Quake1` as mimux-gui does, records the
// extension's calls, and takes the checks' requests on `io.github.mimux.QuakeStandIn`, which also
// sets the agents its `Attention` lists, whether it says what waits, and refuses an answer; an
// answer removes its agent, as the server's next report would. With MIMUX_STANDIN_RECOVERY=1 it
// shows a window it never names, as mimux-gui's recovery window.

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
  <property name="Attention" type="a{sv}" access="read"/>
  <method name="ResizedTo"><arg type="a{sv}" direction="in"/></method>
  <method name="Summoned"><arg type="a{sv}" direction="in"/></method>
  <method name="AnswerAgent"><arg type="a{sv}" direction="in"/></method>
  <method name="ShowAgent"><arg type="a{sv}" direction="in"/></method>
</interface></node>`;
const CONTROL_XML = `<node><interface name="io.github.mimux.QuakeStandIn">
  <method name="Calls"><arg type="s" direction="out"/></method>
  <method name="SetAutohide"><arg type="b" direction="in"/></method>
  <method name="SetPinned"><arg type="b" direction="in"/></method>
  <method name="SetAttention"><arg type="s" direction="in"/></method>
  <method name="SetAvailable"><arg type="b" direction="in"/></method>
  <method name="RefuseNextAnswer"/>
  <method name="OpenDialog"/>
  <method name="CloseDialog"/>
  <method name="Quit"/>
</interface></node>`;

const calls = [{ method: "Started", background }];
let windowPath = "/";
let autohide = false;
let pinned = false;
/** The agents `Attention` lists, as the checks set them: `id`, `revision`, `session`, and so on. */
let agents = [];
/** Whether `Attention` says what waits, as the quake does while it reaches its server. */
let available = true;
let refuseNextAnswer = false;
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

function attention() {
  const listed = available ? agents : [];
  const encode = (agent) => ({
    id: new GLib.Variant("s", agent.id),
    revision: new GLib.Variant("t", agent.revision ?? 1),
    session: new GLib.Variant("s", agent.session ?? agent.id),
    host: new GLib.Variant("s", agent.host ?? ""),
    maker: new GLib.Variant("s", agent.maker ?? "Claude"),
    title: new GLib.Variant("s", agent.title ?? ""),
    kind: new GLib.Variant("s", agent.kind ?? "permission"),
    detail: new GLib.Variant("s", agent.detail ?? ""),
    "since-ms": new GLib.Variant("x", agent.sinceMs ?? Date.now() - 120_000),
    "project-color": new GLib.Variant("s", agent.color ?? "#8adcee"),
    answers: new GLib.Variant("a(ss)", agent.answers ?? []),
    shown: new GLib.Variant("b", agent.shown ?? false),
  });
  const waits = listed.filter((agent) => agent.kind !== "review");
  const reviews = listed.filter((agent) => agent.kind === "review");
  const failedOnly = waits.every((agent) => agent.kind === "failed");
  return new GLib.Variant("a{sv}", {
    mark: new GLib.Variant(
      "s",
      waits.length === 0 ? "" : failedOnly ? "failed" : "needs-owner",
    ),
    entries: new GLib.Variant("aa{sv}", waits.map(encode)),
    reviews: new GLib.Variant("aa{sv}", reviews.map(encode)),
    "inbox-open": new GLib.Variant(
      "b",
      listed.some((agent) => agent.inboxOpen),
    ),
    available: new GLib.Variant("b", available),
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
  get Attention() {
    return attention().deepUnpack();
  },
  AnswerAgent(answer) {
    const id = answer.id.unpack();
    const revision = Number(answer.revision.unpack());
    calls.push({
      method: "AnswerAgent",
      id,
      revision,
      answer: answer.answer.unpack(),
    });
    if (refuseNextAnswer) {
      refuseNextAnswer = false;
      throw new GLib.Error(
        Gio.DBusError,
        Gio.DBusError.FAILED,
        "the agent's wait changed since that request was made",
      );
    }
    const before = agents.length;
    agents = agents.filter(
      (agent) => agent.id !== id || (agent.revision ?? 1) !== revision,
    );
    if (agents.length !== before) {
      changed("Attention", attention());
    }
  },
  ShowAgent(entry) {
    calls.push({ method: "ShowAgent", id: entry.id.unpack() });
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
    SetAttention(json) {
      agents = JSON.parse(json);
      changed("Attention", attention());
    },
    SetAvailable(value) {
      available = value;
      changed("Attention", attention());
    },
    RefuseNextAnswer() {
      refuseNextAnswer = true;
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
