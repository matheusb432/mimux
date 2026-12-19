// Another application's window for the headless shell checks, which focus moves to. With
// MIMUX_CHECK_COPY set, it is another application, the copying window, whose key presses copy that
// text to the clipboard, as an application's Ctrl+C does. With MIMUX_CHECK_ASK set, it stands in
// for the Ask window under the stand-in quake's port, starting minimized as `mimux-gui ask
// --background` does when the variable is `background`, and its `minimize` and `present` actions
// do what mimux-gui's close button and `mimux-gui ask toggle` do without an activation token. With
// MIMUX_CHECK_SESSION_WINDOW set, it stands in for that port's session window: each launch appends
// its arguments and activation token to `$CHECK_OUT/opens.jsonl`, and a launch while it runs
// presents its window with the launch's token, as `mimux-gui open` raises the running window.

import Gdk from "gi://Gdk?version=4.0";
import Gio from "gi://Gio";
import GLib from "gi://GLib";
import Gtk from "gi://Gtk?version=4.0";
import system from "system";

const copied = GLib.getenv("MIMUX_CHECK_COPY");
const ask = GLib.getenv("MIMUX_CHECK_ASK") !== null;
const background = GLib.getenv("MIMUX_CHECK_ASK") === "background";
const sessionWindow = GLib.getenv("MIMUX_CHECK_SESSION_WINDOW") !== null;

function identity() {
  if (sessionWindow) {
    return ["io.github.mimux.Gui.p7999", "Stand-in session window"];
  }
  if (ask) {
    return ["io.github.mimux.Gui.Ask.p7999", "Stand-in Ask"];
  }
  return copied === null
    ? ["io.github.mimux.Check.Other", "Other window"]
    : ["io.github.mimux.Check.Copying", "Copying window"];
}

const [applicationId, title] = identity();

/** Asks Mimux Shell to show the window, as mimux-gui's Ask window does, presenting it otherwise. */
function presentThroughShell(window) {
  const options = { "application-id": new GLib.Variant("s", applicationId) };
  Gio.DBus.session.call(
    "org.gnome.Shell",
    "/io/github/mimux/Shell",
    "io.github.mimux.Shell1",
    "Show",
    new GLib.Variant("(a{sv})", [options]),
    null,
    Gio.DBusCallFlags.NO_AUTO_START,
    1000,
    null,
    (connection, result) => {
      try {
        connection.call_finish(result);
      } catch {
        window.present();
      }
    },
  );
}
/**
 * Appends this launch's arguments and activation token, read from the environment the process
 * started with, since GTK takes the token out of it as it initializes.
 */
function recordOpen() {
  const [, environ] = GLib.file_get_contents("/proc/self/environ");
  const token = new TextDecoder()
    .decode(environ)
    .split("\0")
    .find((assignment) => assignment.startsWith("XDG_ACTIVATION_TOKEN="))
    ?.slice("XDG_ACTIVATION_TOKEN=".length);
  const line = JSON.stringify({
    arguments: system.programArgs,
    token: token ?? "",
  });
  const stream = Gio.File.new_for_path(
    `${GLib.getenv("CHECK_OUT")}/opens.jsonl`,
  ).append_to(Gio.FileCreateFlags.NONE, null);
  stream.write_all(new TextEncoder().encode(`${line}\n`), null);
  stream.close(null);
}

const application = new Gtk.Application({ application_id: applicationId });
if (sessionWindow) {
  recordOpen();
  const context = Gio.SimpleAction.new_stateful(
    "context",
    null,
    new GLib.Variant("(bsss)", [false, "", "", ""]),
  );
  application.add_action(context);
  application.connect("activate", () => {
    const [, bytes] = GLib.file_get_contents(
      `${GLib.getenv("CHECK_OUT")}/opens.jsonl`,
    );
    const last = new TextDecoder().decode(bytes).trimEnd().split("\n").at(-1);
    const [, , , session, , host = ""] = JSON.parse(last).arguments;
    context.set_state(new GLib.Variant("(bsss)", [true, host, session, ""]));
  });
}
application.connect("activate", () => {
  const running = application.get_active_window();
  if (sessionWindow && running !== null) {
    running.present();
    return;
  }
  const window = new Gtk.ApplicationWindow({
    application,
    title,
    default_width: 500,
    default_height: 400,
  });
  if (copied !== null) {
    const keys = new Gtk.EventControllerKey();
    keys.connect("key-pressed", () => {
      const text = new TextEncoder().encode(copied);
      window
        .get_display()
        .get_clipboard()
        .set_content(
          Gdk.ContentProvider.new_for_bytes(
            "text/plain;charset=utf-8",
            new GLib.Bytes(text),
          ),
        );
      return false;
    });
    window.add_controller(keys);
  }
  if (background) {
    window.minimize();
  }
  window.present();
});
if (ask) {
  for (const [name, act] of [
    ["minimize", (window) => window.minimize()],
    ["present", (window) => presentThroughShell(window)],
  ]) {
    const action = new Gio.SimpleAction({ name });
    action.connect("activate", () => {
      const window = application.get_active_window();
      if (window !== null) {
        act(window);
      }
    });
    application.add_action(action);
  }
}
application.run([]);
