// Another application's window for the headless shell checks, which focus moves to. With
// MIMUX_CHECK_COPY set, it is another application, the copying window, whose key presses copy that
// text to the clipboard, as an application's Ctrl+C does. With MIMUX_CHECK_ASK set, it stands in
// for the Ask window under the stand-in quake's port, starting minimized as `mimux-gui ask
// --background` does when the variable is `background`, and its `minimize` and `present` actions
// do what mimux-gui's close button and `mimux-gui ask toggle` do without an activation token.

import Gdk from "gi://Gdk?version=4.0";
import Gio from "gi://Gio";
import GLib from "gi://GLib";
import Gtk from "gi://Gtk?version=4.0";

const copied = GLib.getenv("MIMUX_CHECK_COPY");
const ask = GLib.getenv("MIMUX_CHECK_ASK") !== null;
const background = GLib.getenv("MIMUX_CHECK_ASK") === "background";

function identity() {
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
const application = new Gtk.Application({ application_id: applicationId });
application.connect("activate", () => {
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
