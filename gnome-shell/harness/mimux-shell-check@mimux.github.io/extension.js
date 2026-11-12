// Drives Mimux Shell in a private headless GNOME Shell against the stand-in quake, as a user and
// mimux-gui would, and writes each check's outcome to `$CHECK_OUT/results.json`.

import Clutter from "gi://Clutter";
import Gio from "gi://Gio";
import GLib from "gi://GLib";
import Shell from "gi://Shell";
import St from "gi://St";

import { Extension } from "resource:///org/gnome/shell/extensions/extension.js";
import * as Main from "resource:///org/gnome/shell/ui/main.js";

Gio._promisify(Shell.Screenshot.prototype, "screenshot");
Gio._promisify(Gio.DBusConnection.prototype, "call");

const output = GLib.getenv("CHECK_OUT");
const harness = GLib.getenv("CHECK_HARNESS");
const realGui = GLib.getenv("MIMUX_GUI") ?? "";
const PORT = 7999;
const SHELL_UUID = "mimux-shell@mimux.github.io";

function sleep(milliseconds) {
  return new Promise((resolve) =>
    GLib.timeout_add(GLib.PRIORITY_DEFAULT, milliseconds, () => {
      resolve();
      return GLib.SOURCE_REMOVE;
    }),
  );
}

async function waitFor(what, condition, timeoutMs = 5000) {
  const deadline = GLib.get_monotonic_time() + timeoutMs * 1000;
  for (;;) {
    const value = await condition();
    if (value) {
      return value;
    }
    if (GLib.get_monotonic_time() > deadline) {
      throw new Error(`timed out waiting for ${what}`);
    }
    await sleep(20);
  }
}

function expect(condition, message) {
  if (!condition) {
    throw new Error(message);
  }
}

/** Records the window actor's horizontal translations and whether a transition eased them. */
function watchSlide(actor) {
  const translations = [];
  let eased = false;
  const signals = [
    actor.connect("notify::translation-x", () =>
      translations.push(actor.translation_x),
    ),
    actor.connect("transition-stopped", (_actor, name, finished) => {
      eased ||= name === "translation-x" && finished;
    }),
  ];
  return {
    stop() {
      for (const signal of signals) {
        actor.disconnect(signal);
      }
      return { translations, eased };
    },
  };
}

async function shoot(name) {
  const stream = Gio.File.new_for_path(`${output}/${name}.png`).replace(
    null,
    false,
    Gio.FileCreateFlags.NONE,
    null,
  );
  await new Shell.Screenshot().screenshot(false, stream);
  stream.close(null);
}

async function call(name, path, iface, method, parameters = null) {
  const reply = await Gio.DBus.session.call(
    name,
    path,
    iface,
    method,
    parameters,
    null,
    Gio.DBusCallFlags.NO_AUTO_START,
    5000,
    null,
  );
  return reply.recursiveUnpack();
}

const shell = (method, options = {}) =>
  call(
    "org.gnome.Shell",
    "/io/github/mimux/Shell",
    "io.github.mimux.Shell1",
    method,
    new GLib.Variant("(a{sv})", [options]),
  );

async function shellState() {
  const [state] = await call(
    "org.gnome.Shell",
    "/io/github/mimux/Shell",
    "org.freedesktop.DBus.Properties",
    "Get",
    new GLib.Variant("(ss)", ["io.github.mimux.Shell1", "State"]),
  );
  return state;
}

const standIn = (method, parameters = null, port = PORT) =>
  call(
    `io.github.mimux.Gui.Quake.p${port}`,
    `/io/github/mimux/Gui/Quake/p${port}`,
    "io.github.mimux.QuakeStandIn",
    method,
    parameters,
  );

async function calls(method) {
  const [json] = await standIn("Calls");
  return JSON.parse(json).filter((entry) => entry.method === method);
}

function windowTitled(title) {
  return global.display
    .list_all_windows()
    .find((window) => window.get_title() === title);
}

function launch(commandline, environment = {}) {
  const info = Gio.AppInfo.create_from_commandline(
    commandline,
    null,
    Gio.AppInfoCreateFlags.NONE,
  );
  const context = global.create_app_launch_context(0, -1);
  for (const [name, value] of Object.entries(environment)) {
    context.setenv(name, value);
  }
  info.launch([], context);
}

function dockRect(window, share = 0.4) {
  const area = window.get_work_area_for_monitor(
    global.display.get_primary_monitor(),
  );
  const width = Math.round(area.width * share);
  return {
    x: area.x + area.width - width,
    y: area.y,
    width,
    height: area.height,
  };
}

function frameOf(window) {
  const frame = window.get_frame_rect();
  return { x: frame.x, y: frame.y, width: frame.width, height: frame.height };
}

function sameRect(left, right) {
  return JSON.stringify(left) === JSON.stringify(right);
}

const keyboard = () =>
  Clutter.get_default_backend()
    .get_default_seat()
    .create_virtual_device(Clutter.InputDeviceType.KEYBOARD_DEVICE);
const pointer = () =>
  Clutter.get_default_backend()
    .get_default_seat()
    .create_virtual_device(Clutter.InputDeviceType.POINTER_DEVICE);
const now = () => GLib.get_monotonic_time();

async function key(device, keyval, pressed) {
  device.notify_keyval(
    now(),
    keyval,
    pressed ? Clutter.KeyState.PRESSED : Clutter.KeyState.RELEASED,
  );
  await sleep(40);
}

async function tap(device, keyval) {
  await key(device, keyval, true);
  await key(device, keyval, false);
}

async function chord(device) {
  await key(device, Clutter.KEY_Control_L, true);
  await tap(device, Clutter.KEY_space);
  await key(device, Clutter.KEY_Control_L, false);
}

async function standInPresent(port = PORT) {
  const [owned] = await call(
    "org.freedesktop.DBus",
    "/org/freedesktop/DBus",
    "org.freedesktop.DBus",
    "NameHasOwner",
    new GLib.Variant("(s)", [`io.github.mimux.Gui.Quake.p${port}`]),
  );
  return owned;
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

async function checks(record) {
  const keys = keyboard();
  const quakeWindow = () => windowTitled("Stand-in quake");

  await record("adopts and docks a quake it did not launch", async () => {
    launch(`gjs -m ${harness}/stand-in-quake.js`);
    const window = await waitFor("the stand-in's window", quakeWindow);
    await waitFor(
      "the quake to show",
      async () => (await shellState()) === "shown",
    );
    await waitFor("the docked frame", () =>
      sameRect(frameOf(window), dockRect(window)),
    );
    expect(window.is_on_all_workspaces(), "the quake is on every workspace");
    expect(
      window.skip_taskbar === true,
      "the quake skips the taskbar and Alt+Tab",
    );
    expect(global.display.focus_window === window, "the shown quake has focus");
    const summoned = await calls("Summoned");
    expect(
      summoned.length === 1 && summoned[0].reason === "request",
      JSON.stringify(summoned),
    );
    await shoot("shown");
  });

  await record("the chord hides a focused quake", async () => {
    const window = quakeWindow();
    await chord(keys);
    await waitFor(
      "the quake to hide",
      async () => (await shellState()) === "hidden",
    );
    expect(window.minimized, "the hidden quake is minimized");
    expect((await calls("Started")).length === 1, "the quake kept running");
  });

  await record("the chord slides a hidden quake in from its edge", async () => {
    const window = quakeWindow();
    const actor = window.get_compositor_private();
    const motion = watchSlide(actor);
    await key(keys, Clutter.KEY_Control_L, true);
    await tap(keys, Clutter.KEY_space);
    await key(keys, Clutter.KEY_Control_L, false);
    await waitFor(
      "the quake to show",
      async () => (await shellState()) === "shown",
    );
    const { translations, eased } = motion.stop();
    expect(
      translations[0] >= window.get_frame_rect().width && eased,
      `eased in from past the right edge: ${translations.slice(0, 4)} eased=${eased}`,
    );
    expect(actor.translation_x === 0, "the slide ends docked");
    expect(
      sameRect(frameOf(window), dockRect(window)),
      "docked after the slide",
    );
    await waitFor(
      "the quake's focus",
      () => global.display.focus_window === window,
    );
  });

  await record(
    "with Ctrl held, each Space shows or hides the quake in turn",
    async () => {
      await chord(keys);
      await waitFor(
        "the quake to hide",
        async () => (await shellState()) === "hidden",
      );
      const shownAndFocused = async () =>
        (await shellState()) === "shown" &&
        global.display.focus_window === quakeWindow();
      await key(keys, Clutter.KEY_Control_L, true);
      await tap(keys, Clutter.KEY_space);
      await waitFor("the quake to show with focus", shownAndFocused);
      await tap(keys, Clutter.KEY_space);
      await waitFor(
        "the held chord's next press to hide the quake",
        async () => (await shellState()) === "hidden",
      );
      await tap(keys, Clutter.KEY_space);
      await waitFor("the quake to show again with focus", shownAndFocused);
      await key(keys, Clutter.KEY_Control_L, false);
    },
  );

  await record(
    "the chord focuses a quake that shows without focus",
    async () => {
      launch(`gjs -m ${harness}/other-window.js`);
      const other = await waitFor("the other window", () =>
        windowTitled("Other window"),
      );
      await waitFor(
        "the other window's focus",
        () => global.display.focus_window === other,
      );
      expect(
        (await shellState()) === "shown",
        "autohide is off, so the quake stays",
      );
      await chord(keys);
      await waitFor(
        "the quake's focus",
        () => global.display.focus_window === quakeWindow(),
      );
      expect((await shellState()) === "shown", "focusing does not hide it");
    },
  );

  await record(
    "autohide waits, then hides when focus moves on the quake's monitor",
    async () => {
      await standIn("SetAutohide", new GLib.Variant("(b)", [true]));
      await sleep(100);
      const other = windowTitled("Other window");
      Main.activateWindow(other, global.get_current_time());
      await sleep(120);
      expect((await shellState()) === "shown", "autohide waits before hiding");
      await waitFor(
        "autohide",
        async () => (await shellState()) === "hidden",
        3000,
      );
    },
  );

  await record("a pin keeps the quake shown when focus leaves", async () => {
    await standIn("SetPinned", new GLib.Variant("(b)", [true]));
    await shell("Show");
    await waitFor(
      "the quake to show",
      async () => (await shellState()) === "shown",
    );
    Main.activateWindow(
      windowTitled("Other window"),
      global.get_current_time(),
    );
    await sleep(900);
    expect((await shellState()) === "shown", "the pinned quake stays");
    await shoot("pinned");
    await standIn("SetPinned", new GLib.Variant("(b)", [false]));
  });

  await record("the quake's own dialog does not hide it", async () => {
    await shell("Show");
    await waitFor(
      "the quake's focus",
      () => global.display.focus_window === quakeWindow(),
    );
    await standIn("OpenDialog");
    await waitFor(
      "the dialog's focus",
      () => global.display.focus_window?.get_title() === "Stand-in dialog",
    );
    await sleep(900);
    expect(
      (await shellState()) === "shown",
      "the dialog leaves the quake shown",
    );
    await standIn("CloseDialog");
    await standIn("SetAutohide", new GLib.Variant("(b)", [false]));
    await sleep(100);
  });

  await record("reduced motion shows and hides without a slide", async () => {
    const window = quakeWindow();
    const actor = window.get_compositor_private();
    const interfaceSettings = new Gio.Settings({
      schema_id: "org.gnome.desktop.interface",
    });
    interfaceSettings.set_boolean("enable-animations", false);
    try {
      await waitFor(
        "animations off",
        () => !St.Settings.get().enable_animations,
      );
      const motion = watchSlide(actor);
      await shell("Hide");
      expect((await shellState()) === "hidden", "hidden at once");
      await shell("Show");
      expect((await shellState()) === "shown", "shown at once");
      const { translations, eased } = motion.stop();
      expect(!eased, "nothing eased");
      expect(
        translations.every((x) => x === 0 || x > window.get_frame_rect().width),
        `no frames mid-slide: ${translations}`,
      );
    } finally {
      interfaceSettings.set_boolean("enable-animations", true);
      await waitFor("animations on", () => St.Settings.get().enable_animations);
    }
  });

  await record(
    "Shell1 hides and shows, and a show takes over a hide mid-slide",
    async () => {
      const window = quakeWindow();
      const actor = window.get_compositor_private();
      // A private display draws as fast as it can, so a slowed slide leaves time to catch it.
      St.Settings.get().slow_down_factor = 40;
      try {
        await shell("Hide");
        await waitFor(
          "the hide mid-slide",
          () => actor.translation_x > 0,
          2000,
        );
        expect((await shellState()) === "hiding", "the hide slides");
        await shell("Show", { reason: new GLib.Variant("s", "waiting-agent") });
        await waitFor(
          "the quake to show",
          async () => (await shellState()) === "shown",
          10_000,
        );
      } finally {
        St.Settings.get().slow_down_factor = 1;
      }
      expect(!window.minimized, "the interrupted hide never minimized");
      expect(actor.translation_x === 0, "back in place");
      const summoned = await calls("Summoned");
      expect(
        summoned.at(-1).reason === "waiting-agent",
        JSON.stringify(summoned),
      );
    },
  );

  await record(
    "a resize is reported for its monitor and kept across shows",
    async () => {
      const window = quakeWindow();
      Main.activateWindow(window, global.get_current_time());
      const frame = frameOf(window);
      const mouse = pointer();
      const x = frame.x + 3;
      const y = frame.y + Math.round(frame.height / 2);
      mouse.notify_absolute_motion(now(), x, y);
      await sleep(100);
      await key(keys, Clutter.KEY_Super_L, true);
      mouse.notify_button(
        now(),
        Clutter.BUTTON_MIDDLE,
        Clutter.ButtonState.PRESSED,
      );
      await sleep(100);
      for (let step = 1; step <= 10; step++) {
        mouse.notify_absolute_motion(now(), x - step * 20, y);
        await sleep(30);
      }
      mouse.notify_button(
        now(),
        Clutter.BUTTON_MIDDLE,
        Clutter.ButtonState.RELEASED,
      );
      await key(keys, Clutter.KEY_Super_L, false);
      const resized = await waitFor("the resize report", async () => {
        const all = await calls("ResizedTo");
        return all.length > 0 ? all.at(-1) : null;
      });
      const area = window.get_work_area_for_monitor(window.get_monitor());
      const share = resized.size[0];
      expect(
        share > 0.4 + 0.05,
        `wider than before: ${JSON.stringify(resized)}`,
      );
      expect(resized.connector.length > 0, "names the monitor's connector");
      await waitFor("the docked wider frame", () =>
        sameRect(frameOf(window), dockRect(window, share)),
      );
      await shell("Hide");
      await waitFor(
        "the quake to hide",
        async () => (await shellState()) === "hidden",
      );
      await shell("Show");
      await waitFor(
        "the quake to show",
        async () => (await shellState()) === "shown",
      );
      expect(
        Math.abs(frameOf(window).width - Math.round(area.width * share)) <= 1,
        "the resized width came back",
      );
      await shoot("resized");
    },
  );

  await record(
    "re-enabling the extension, as after the lock screen, keeps the quake as it was",
    async () => {
      const window = quakeWindow();
      const actor = window.get_compositor_private();
      const reenable = async () => {
        Main.extensionManager.disableExtension(SHELL_UUID);
        await sleep(300);
        Main.extensionManager.enableExtension(SHELL_UUID);
        await sleep(2500);
      };
      await shell("Show");
      await waitFor(
        "the quake to show",
        async () => (await shellState()) === "shown",
      );
      const frame = frameOf(window);
      await reenable();
      expect((await shellState()) === "shown", "still shown");
      expect(!window.minimized && actor.opacity === 255, "still visible");
      expect(sameRect(frameOf(window), frame), "still docked");
      expect(
        window.skip_taskbar === true,
        "kept out of the window lists again",
      );
      await shell("Hide");
      await waitFor(
        "the quake to hide",
        async () => (await shellState()) === "hidden",
      );
      await reenable();
      const state = await shellState();
      expect(state === "hidden", `still hidden, not ${state}`);
      expect(window.minimized, "still minimized");
    },
  );

  await record("an exited quake starts again hidden", async () => {
    await standIn("Quit");
    await waitFor("the quake to exit", async () => !(await standInPresent()));
    await waitFor(
      "the relaunch",
      async () => {
        try {
          return (await calls("Started")).some((started) => started.background);
        } catch {
          return false;
        }
      },
      15_000,
    );
    await waitFor(
      "the quake to dock hidden",
      async () => (await shellState()) === "hidden",
      8000,
    );
    const window = quakeWindow();
    expect(window.minimized, "the relaunched quake is minimized");
    expect((await calls("Summoned")).length === 0, "nothing summoned it");
  });

  await record("never docks a window the quake does not name", async () => {
    launch(`gjs -m ${harness}/stand-in-quake.js`, {
      MIMUX_STANDIN_PORT: "7997",
      MIMUX_STANDIN_RECOVERY: "1",
    });
    const window = await waitFor("the recovery stand-in", () =>
      windowTitled("Stand-in recovery"),
    );
    await sleep(2000);
    expect(window.get_compositor_private().opacity === 255, "the window shows");
    expect(!window.is_on_all_workspaces(), "not stuck to every workspace");
    expect(window.skip_taskbar !== true, "still in the window lists");
    expect(!sameRect(frameOf(window), dockRect(window)), "not docked");
    await standIn("Quit", null, 7997);
  });

  if (realGui !== "") {
    await record("never docks mimux-gui's recovery window", async () => {
      launch(`${realGui} --port 7996 quake`, {
        MIMUX_CONFIG: `${output}/config.toml`,
      });
      const window = await waitFor(
        "mimux-gui's recovery window",
        () => windowTitled("Mimux — Server unreachable"),
        20_000,
      );
      await sleep(2000);
      expect(
        window.get_compositor_private().opacity === 255,
        "the window shows",
      );
      expect(!window.is_on_all_workspaces(), "not stuck to every workspace");
      expect(window.skip_taskbar !== true, "still in the window lists");
      await shoot("recovery");
      window.delete(global.get_current_time());
    });
  }
}

/** GNOME Shell re-enables every extension loaded after one it disables, so this runs once. */
let started = false;

export default class MimuxShellCheck extends Extension {
  enable() {
    if (started) {
      return;
    }
    started = true;
    this._run().catch((error) =>
      GLib.file_set_contents(
        `${output}/done`,
        `error: ${error}\n${error.stack}`,
      ),
    );
  }

  disable() {}

  async _run() {
    await startupComplete();
    // The shell turns animations off under software rendering; the slides are what is checked.
    if (!global.backend.is_rendering_hardware_accelerated()) {
      St.Settings.get().uninhibit_animations();
    }
    await sleep(500);
    GLib.file_set_contents(
      `${output}/environment.log`,
      `animations=${St.Settings.get().enable_animations} hardware=${global.backend.is_rendering_hardware_accelerated()}\n`,
    );
    Main.overview.hide();
    const results = [];
    const record = async (name, check) => {
      try {
        await check();
        results.push({ name, ok: true });
      } catch (error) {
        results.push({
          name,
          ok: false,
          error: `${error}`,
          stack: error.stack,
        });
      }
      GLib.file_set_contents(
        `${output}/results.json`,
        JSON.stringify(results, null, 2),
      );
    };
    await checks(record);
    GLib.file_set_contents(`${output}/done`, "ok");
  }
}
