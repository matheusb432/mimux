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

/** Activates the stand-in Ask window's application action `action`, with no activation token. */
const standInAsk = (action) =>
  call(
    `io.github.mimux.Gui.Ask.p${PORT}`,
    `/io/github/mimux/Gui/Ask/p${PORT}`,
    "org.gtk.Actions",
    "Activate",
    new GLib.Variant("(sava{sv})", [action, [], {}]),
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

/** Whether the dash, which lists running applications, shows `window`'s application. */
function inDash(window) {
  const app = Shell.WindowTracker.get_default().get_window_app(window);
  return Shell.AppSystem.get_default().get_running().includes(app);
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

/** GNOME 51 drops `Clutter.get_default_backend` for the stage context's backend. */
const seat = () =>
  (
    global.stage.context?.get_backend?.() ?? Clutter.get_default_backend()
  ).get_default_seat();
const keyboard = () =>
  seat().create_virtual_device(Clutter.InputDeviceType.KEYBOARD_DEVICE);
const pointer = () =>
  seat().create_virtual_device(Clutter.InputDeviceType.POINTER_DEVICE);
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

async function combo(device, ...keyvals) {
  for (const keyval of keyvals) {
    await key(device, keyval, true);
  }
  for (const keyval of [...keyvals].reverse()) {
    await key(device, keyval, false);
  }
}

function clipboardText(type) {
  return new Promise((resolve) =>
    St.Clipboard.get_default().get_text(type, (_clipboard, text) =>
      resolve(text),
    ),
  );
}

/** Types `text` a character at a time, a line break as Return. */
async function typeText(device, text) {
  for (const character of text) {
    await tap(
      device,
      character === "\n"
        ? Clutter.KEY_Return
        : Clutter.unicode_to_keysym(character.codePointAt(0)),
    );
  }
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
    expect(!inDash(window), "the quake has no dash icon");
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
    expect(!inDash(window), "the hidden quake has no dash icon");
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

  await record(
    "a pin keeps the quake shown and above when focus leaves",
    async () => {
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
      expect(quakeWindow().is_above(), "the pinned quake stays above");
      await shoot("pinned");
      await standIn("SetPinned", new GLib.Variant("(b)", [false]));
      await waitFor(
        "the quake to leave the top",
        () => !quakeWindow().is_above(),
      );
    },
  );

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

  await attentionChecks(record, quakeWindow, keys);

  await record("lists the Ask window only while it shows", async () => {
    launch(`gjs -m ${harness}/other-window.js`, { MIMUX_CHECK_ASK: "1" });
    const window = await waitFor("the stand-in Ask window", () =>
      windowTitled("Stand-in Ask"),
    );
    await waitFor("the shown Ask window in the dash", () => inDash(window));
    expect(window.skip_taskbar !== true, "the shown Ask window is in Alt+Tab");
    window.minimize();
    await waitFor(
      "the minimized Ask window to leave the dash",
      () => !inDash(window),
    );
    expect(window.skip_taskbar === true, "the hidden Ask window skips Alt+Tab");
    window.activate(global.get_current_time());
    await waitFor("the raised Ask window back in the dash", () =>
      inDash(window),
    );
    expect(window.skip_taskbar !== true, "the raised Ask window is in Alt+Tab");
    window.delete(global.get_current_time());
  });

  await record(
    "a summon without a token raises the hidden Ask window",
    async () => {
      windowTitled("Stand-in Ask")?.delete(global.get_current_time());
      await waitFor(
        "the previous stand-in Ask window to close",
        () => !windowTitled("Stand-in Ask"),
      );
      launch(`gjs -m ${harness}/other-window.js`, {
        MIMUX_CHECK_ASK: "background",
      });
      const window = await waitFor("the stand-in Ask window", () =>
        windowTitled("Stand-in Ask"),
      );
      await sleep(1000);
      expect(window.minimized, "the background start stays minimized");
      expect(!inDash(window), "the background start has no dash icon");
      for (const summon of ["the first summon", "a summon after closing"]) {
        await standInAsk("present");
        await waitFor(
          `${summon} to raise the Ask window`,
          () => !window.minimized,
        );
        await waitFor(`${summon} to focus the Ask window`, () =>
          window.has_focus(),
        );
        expect(
          inDash(window),
          `the Ask window raised by ${summon} is in the dash`,
        );
        await standInAsk("minimize");
        await waitFor(
          "the Ask window minimizing itself",
          () => window.minimized,
        );
      }
      window.delete(global.get_current_time());
      const refused = await shell("Show", {
        "application-id": new GLib.Variant(
          "s",
          `io.github.mimux.Gui.Ask.p${PORT - 1}`,
        ),
      }).then(
        () => false,
        () => true,
      );
      expect(refused, "showing an Ask window that does not run fails");
    },
  );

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
    await record(
      "docks mimux-gui's quake while no server answers, and opens a local shell",
      async () => {
        launch(`${realGui} --port 7996 quake`, {
          MIMUX_CONFIG: `${output}/config.toml`,
          SHELL: "/bin/bash",
        });
        const quake = await waitFor(
          "mimux-gui's quake",
          () =>
            global.display
              .list_all_windows()
              .find(
                (window) =>
                  window.get_gtk_application_id() ===
                  "io.github.mimux.Gui.Quake.p7996",
              ),
          20_000,
        );
        await waitFor("the docked quake", () =>
          sameRect(frameOf(quake), dockRect(quake)),
        );
        expect(
          windowTitled("Mimux — Server unreachable") === undefined,
          "no recovery window opens",
        );
        // The panel rises over the terminal after the window maps.
        await sleep(2000);
        await shoot("quake-without-server");
        Main.activateWindow(quake, global.get_current_time());
        await waitFor(
          "the quake's focus",
          () => global.display.focus_window === quake,
        );
        await combo(
          keys,
          Clutter.KEY_Control_L,
          Clutter.KEY_Shift_L,
          Clutter.KEY_t,
        );
        await sleep(1500);
        await typeText(keys, "echo local shell $((6*7))\n");
        await sleep(1500);
        await shoot("quake-local-shell");
        quake.delete(global.get_current_time());
        await waitFor(
          "the quake to close",
          () => !global.display.list_all_windows().includes(quake),
        );
      },
    );

    await copyChecks(record, keys);
    await scrollChecks(record);
  }
}

const ATLAS = {
  id: "/claude/c-atlas",
  revision: 1,
  session: "atlas",
  host: "gus",
  kind: "permission",
  detail: "just test",
  answers: [
    ["allow-once", "Allow once"],
    ["deny", "Deny"],
  ],
};
const QUILL = {
  id: "/claude/c-quill",
  revision: 2,
  session: "quill",
  kind: "question",
  detail: "How should pipelines move?",
  answers: [
    ["option-0", "Shim"],
    ["option-1", "Rewrite"],
  ],
};
const LUMEN = {
  id: "/codex/c-lumen",
  revision: 4,
  session: "lumen",
  maker: "Codex",
  kind: "failed",
  detail: "overloaded",
  answers: [["retry", "Retry turn"]],
};

const setAgents = (agents) =>
  standIn("SetAttention", new GLib.Variant("(s)", [JSON.stringify(agents)]));

const setAvailable = (available) =>
  standIn("SetAvailable", new GLib.Variant("(b)", [available]));

const indicator = () => Main.panel.statusArea[`${SHELL_UUID}-attention`];

function menuWidgets(name) {
  const matching = [];
  const visit = (actor) => {
    if (
      actor.mapped &&
      actor.has_style_class_name?.(`mimux-attention-${name}`)
    ) {
      matching.push(actor);
    }
    for (const child of actor.get_children()) visit(child);
  };
  visit(indicator().menu.actor);
  return matching;
}

async function pressMenu(name, index = 0) {
  const widget = await waitFor(`menu ${name}`, () => menuWidgets(name)[index]);
  await sleep(180);
  await click(widget, Clutter.BUTTON_PRIMARY);
}

function previewText() {
  const preview = Main.uiGroup
    .get_children()
    .find(
      (actor) =>
        actor.mapped && actor.has_style_class_name?.("mimux-attention-preview"),
    );
  if (!preview) {
    return "";
  }
  const labels = (actor) =>
    actor instanceof St.Label
      ? actor.text
      : actor.get_children().map(labels).join(" ");
  return labels(preview);
}

function mimuxNotifications() {
  const source = Main.messageTray
    .getSources()
    .find((candidate) => candidate.title === "Mimux");
  return source?.notifications ?? [];
}

function actionsOf(notification) {
  return notification.actions ?? notification._actions ?? [];
}

function invoke(notification, label) {
  const action = actionsOf(notification).find(
    (candidate) => candidate.label === label,
  );
  expect(action !== undefined, `the notification offers ${label}`);
  // GNOME 47 wraps each action in an object that runs it as GNOME's button does.
  if (typeof action.activate === "function") {
    action.activate();
  } else {
    action.callback();
  }
}

const SESSION_WINDOW_TITLE = "Stand-in session window";

/** What the stand-in session window was launched with, oldest first. */
function sessionWindowOpens() {
  const path = `${output}/opens.jsonl`;
  if (!GLib.file_test(path, GLib.FileTest.EXISTS)) {
    return [];
  }
  const [, bytes] = GLib.file_get_contents(path);
  return new TextDecoder()
    .decode(bytes)
    .split("\n")
    .filter((line) => line !== "")
    .map((line) => JSON.parse(line));
}

/** Waits for the launch after the first `count` and returns it. */
function openAfter(what, count) {
  return waitFor(what, () => sessionWindowOpens()[count] ?? null);
}

/** Expects `open` to show `session` with an activation token, as `mimux-gui open` takes it. */
function expectOpens(open, ...session) {
  const expected = JSON.stringify(["--port", `${PORT}`, "open", ...session]);
  expect(
    JSON.stringify(open.arguments) === expected,
    `launched with ${JSON.stringify(open.arguments)}, not ${expected}`,
  );
  expect(open.token !== "", "launched with an activation token");
}

const sessionWindowFocused = () =>
  global.display.focus_window?.get_title() === SESSION_WINDOW_TITLE;

/** The mapped views GNOME Shell built for `notification` beneath `root`. */
function viewsOf(notification, root) {
  const found = [];
  const visit = (actor) => {
    if (actor.notification === notification && actor.mapped) {
      found.push(actor);
    }
    for (const child of actor.get_children()) {
      visit(child);
    }
  };
  visit(root);
  return found;
}

function moveOnto(actor) {
  const [x, y] = actor.get_transformed_position();
  const [width, height] = actor.get_transformed_size();
  const mouse = pointer();
  mouse.notify_absolute_motion(now(), x + width / 2, y + height / 2);
  return mouse;
}

/** Clicks the middle of `actor` with `button`. */
async function click(actor, button) {
  await waitFor(
    "click target layout",
    () => actor.mapped && actor.has_allocation(),
  );
  const mouse = moveOnto(actor);
  await sleep(100);
  mouse.notify_button(now(), button, Clutter.ButtonState.PRESSED);
  await sleep(60);
  mouse.notify_button(now(), button, Clutter.ButtonState.RELEASED);
}

/** The button labeled `label` beneath `actor`, or undefined. */
function buttonLabeled(actor, label) {
  if (actor === undefined) {
    return undefined;
  }
  if (actor instanceof St.Button && actor.label === label) {
    return actor;
  }
  for (const child of actor.get_children()) {
    const found = buttonLabeled(child, label);
    if (found !== undefined) {
      return found;
    }
  }
  return undefined;
}

/** Waits for `notification`'s banner to finish sliding in, and returns it. */
async function bannerOf(notification) {
  const banner = await waitFor("its banner", () =>
    viewsOf(notification, Main.messageTray).at(0),
  );
  await sleep(500);
  return banner;
}

/**
 * The top bar's count and menu and the notifications' answers and withdrawals, for agents the
 * stand-in quake lists as waiting; the checks change that list as an answer from the phone or the
 * CLI would. Starts and ends with the quake hidden.
 */
async function attentionChecks(record, quakeWindow, keys) {
  const hidden = async () => (await shellState()) === "hidden";
  const shown = async () => (await shellState()) === "shown";

  await record(
    "Shell1 names the quake whose attention it shows, and follows the port",
    async () => {
      const attentionQuake = async () => {
        const [id] = await call(
          "org.gnome.Shell",
          "/io/github/mimux/Shell",
          "org.freedesktop.DBus.Properties",
          "Get",
          new GLib.Variant("(ss)", [
            "io.github.mimux.Shell1",
            "AttentionQuake",
          ]),
        );
        return id;
      };
      const standInId = `io.github.mimux.Gui.Quake.p${PORT}`;
      const otherId = `io.github.mimux.Gui.Quake.p${PORT + 1}`;
      expect(
        (await attentionQuake()) === standInId,
        `names the stand-in: ${await attentionQuake()}`,
      );
      const announced = [];
      const subscription = Gio.DBus.session.signal_subscribe(
        "org.gnome.Shell",
        "org.freedesktop.DBus.Properties",
        "PropertiesChanged",
        "/io/github/mimux/Shell",
        "io.github.mimux.Shell1",
        Gio.DBusSignalFlags.NONE,
        (_connection, _sender, _path, _interface, _signal, parameters) => {
          const [, changed] = parameters.recursiveUnpack();
          if (typeof changed.AttentionQuake === "string") {
            announced.push(changed.AttentionQuake);
          }
        },
      );
      const settings = Main.extensionManager
        .lookup(SHELL_UUID)
        .stateObj.getSettings();
      const port = settings.get_uint("port");
      try {
        settings.set_uint("port", PORT + 1);
        await waitFor(
          "the other port's quake announced",
          async () =>
            announced.includes(otherId) && (await attentionQuake()) === otherId,
        );
      } finally {
        settings.set_uint("port", port);
      }
      try {
        await waitFor(
          "the stand-in announced again",
          async () =>
            announced.at(-1) === standInId &&
            (await attentionQuake()) === standInId,
        );
      } finally {
        Gio.DBus.session.signal_unsubscribe(subscription);
      }
    },
  );

  await record(
    "the top bar opens the first waiting session on primary click and offers the menu on secondary click",
    async () => {
      await setAgents([]);
      await sleep(300);
      expect(!indicator().visible, "hidden while nothing needs the owner");
      await setAgents([ATLAS, QUILL, LUMEN]);
      await waitFor(
        "the indicator's count",
        () =>
          indicator().visible && indicator().accessible_name === "3 need you",
      );
      expect(
        indicator().has_style_class_name("mimux-attention-waiting"),
        "tinted amber while an agent waits",
      );
      await shoot("attention-indicator");
      const beforeClick = sessionWindowOpens().length;
      const focus = global.display.focus_window;
      const mouse = moveOnto(indicator());
      await waitFor(
        "preview of the first agent",
        () =>
          previewText().includes("atlas on gus") &&
          previewText().includes("just test"),
      );
      expect(
        !indicator().menu.isOpen && global.display.focus_window === focus,
        "hover leaves the menu closed and focus in place",
      );
      await sleep(200);
      await shoot("attention-preview");
      mouse.notify_absolute_motion(now(), 300, 300);
      await waitFor("preview to leave", () => !previewText());
      await click(indicator(), Clutter.BUTTON_PRIMARY);
      expect(!indicator().menu.isOpen, "a primary click skips the menu");
      expectOpens(
        await openAfter("the indicator to open the first session", beforeClick),
        "atlas",
        "--host",
        "gus",
      );
      await waitFor("the first session to take focus", sessionWindowFocused);
      mouse.notify_absolute_motion(now(), 300, 300);
      await sleep(100);
      moveOnto(indicator());
      await waitFor("preview of the next agent", () =>
        previewText().includes(QUILL.detail),
      );
      await click(indicator(), Clutter.BUTTON_PRIMARY);
      expectOpens(
        await openAfter("the indicator to cycle to quill", beforeClick + 1),
        "quill",
      );
      await click(indicator(), Clutter.BUTTON_SECONDARY);
      await waitFor("the indicator menu", () => indicator().menu.isOpen);
      await sleep(500);
      expect(!previewText(), "the menu replaces the preview");
      await shoot("attention-menu");
      const items = menuWidgets("row");
      expect(items.length === 3, `three rows: ${items.length}`);
      const opened = sessionWindowOpens().length;
      expect(opened === beforeClick + 2, "one open per primary click");
      await click(items[0], Clutter.BUTTON_PRIMARY);
      expectOpens(
        await openAfter("the session window asked for atlas", opened),
        "atlas",
        "--host",
        "gus",
      );
      await waitFor("the session window to take focus", sessionWindowFocused);
      expect(await hidden(), "a click on a row leaves the quake hidden");

      indicator().menu.open();
      await sleep(500);
      await click(menuWidgets("row")[1], Clutter.BUTTON_SECONDARY);
      await waitFor("the quake on quill", async () =>
        (await calls("ShowAgent")).some((call) => call.id === QUILL.id),
      );
      await waitFor("the quake to show", shown);
      expect(
        sessionWindowOpens().length === opened + 1,
        "a secondary click on a row opens no session window",
      );
      indicator().menu.close();
      await shell("Hide");
      await waitFor("the quake to hide", hidden);

      await click(indicator(), Clutter.BUTTON_MIDDLE);
      await waitFor(
        "middle-click to open the first agent in the quake",
        async () =>
          (await calls("ShowAgent")).at(-1)?.id === ATLAS.id && (await shown()),
      );
      expect(!indicator().menu.isOpen, "middle-click skips the menu");
      await shell("Hide");
      await waitFor("the quake to hide", hidden);

      await setAgents([LUMEN]);
      await waitFor("the failed tint", () =>
        indicator().has_style_class_name("mimux-attention-failed"),
      );
      for (const notification of mimuxNotifications()) {
        notification.destroy();
      }
      await setAgents([]);
      await waitFor("the indicator to hide", () => !indicator().visible);
      const settings = Main.extensionManager
        .lookup(SHELL_UUID)
        .stateObj.getSettings();
      settings.set_boolean("indicator-always-visible", true);
      await waitFor("the kept indicator", () => indicator().visible);
      expect(indicator().accessible_name === "0 need you", "counts none");
      settings.set_boolean("indicator-always-visible", false);
      await waitFor("the indicator to hide again", () => !indicator().visible);
    },
  );

  await record(
    "a permission's notification allows once without raising the quake, and leaves once answered",
    async () => {
      // Each wait notifies once, so each check lists waits the earlier ones did not.
      const atlas = { ...ATLAS, revision: 11 };
      await setAgents([atlas]);
      const [notification] = await waitFor("the notification", () => {
        const posted = mimuxNotifications();
        return posted.length === 1 ? posted : null;
      });
      expect(
        notification.title === "Claude · atlas on gus",
        `titled: ${notification.title}`,
      );
      expect(
        notification.body === "Asks to run just test",
        `body: ${notification.body}`,
      );
      const labels = actionsOf(notification).map((action) => action.label);
      expect(
        JSON.stringify(labels) === '["Allow once","Deny","Open"]',
        `buttons: ${labels}`,
      );
      await sleep(300);
      await shoot("attention-notification");
      expect(await hidden(), "a notification raises nothing");
      expect(
        global.display.focus_window !== quakeWindow(),
        "a notification takes no focus",
      );
      invoke(notification, "Allow once");
      await waitFor("the answer", async () =>
        (await calls("AnswerAgent")).some(
          (call) =>
            call.id === ATLAS.id &&
            call.revision === atlas.revision &&
            call.answer === "allow-once",
        ),
      );
      await waitFor(
        "the answered notification to leave",
        () => mimuxNotifications().length === 0,
      );
      expect(await hidden(), "answering raises nothing");
    },
  );

  await record(
    "a failed turn's notification retries, and one answered elsewhere leaves",
    async () => {
      await setAgents([
        { ...LUMEN, revision: 12 },
        { ...QUILL, revision: 13 },
      ]);
      const posted = await waitFor("both notifications", () => {
        const all = mimuxNotifications();
        return all.length === 2 ? all : null;
      });
      const lumen = posted.find((notification) =>
        notification.title.includes("lumen"),
      );
      const quill = posted.find((notification) =>
        notification.title.includes("quill"),
      );
      expect(
        JSON.stringify(actionsOf(lumen).map((action) => action.label)) ===
          '["Retry turn","Open"]',
        "a failed turn offers Retry and Open",
      );
      expect(
        JSON.stringify(actionsOf(quill).map((action) => action.label)) ===
          '["Open"]',
        "a question offers Open",
      );
      invoke(lumen, "Retry turn");
      await waitFor("the retry", async () =>
        (await calls("AnswerAgent")).some(
          (call) => call.id === LUMEN.id && call.answer === "retry",
        ),
      );
      await waitFor(
        "the retried notification to leave",
        () =>
          mimuxNotifications().length === 1 &&
          mimuxNotifications()[0] === quill,
      );
      // The phone or `mimux agents` answered quill: the quake no longer lists it.
      await setAgents([]);
      await waitFor(
        "the notification answered elsewhere to leave",
        () => mimuxNotifications().length === 0,
      );
    },
  );

  await record(
    "a notification's click and Open show the session window, and a secondary click on its banner or list row the quake",
    async () => {
      const only = () => {
        const posted = mimuxNotifications();
        return posted.length === 1 ? posted[0] : null;
      };
      const none = () => mimuxNotifications().length === 0;
      const quakeOnQuill = (asked) => async () => {
        const shows = await calls("ShowAgent");
        return shows.length > asked && shows.at(-1).id === QUILL.id;
      };
      const opened = sessionWindowOpens().length;
      windowTitled(SESSION_WINDOW_TITLE).minimize();
      await waitFor(
        "the session window to lose focus",
        () => !sessionWindowFocused(),
      );

      await setAgents([{ ...QUILL, revision: 14 }]);
      // A banner shows its buttons once the pointer moves onto it.
      const banner = await bannerOf(await waitFor("the notification", only));
      const [bannerX, bannerY] = banner.get_transformed_position();
      pointer().notify_absolute_motion(now(), bannerX + 20, bannerY + 20);
      const open = await waitFor("its Open button", () => {
        const button = buttonLabeled(banner, "Open");
        return button?.mapped ? button : null;
      });
      await sleep(500);
      await shoot("attention-notification-open");
      await click(open, Clutter.BUTTON_PRIMARY);
      expectOpens(
        await openAfter("Open to ask the session window for quill", opened),
        "quill",
      );
      await waitFor(
        "the running session window to come forward",
        sessionWindowFocused,
      );
      await waitFor("the opened notification to leave", none);
      expect(await hidden(), "Open leaves the quake hidden");

      await setAgents([{ ...QUILL, revision: 15 }]);
      let notification = await waitFor("the next notification", only);
      await click(await bannerOf(notification), Clutter.BUTTON_PRIMARY);
      expectOpens(
        await openAfter("a click to ask for quill", opened + 1),
        "quill",
      );
      await waitFor("the clicked notification to leave", none);

      await setAgents([{ ...QUILL, revision: 16 }]);
      notification = await waitFor("the next notification", only);
      let asked = (await calls("ShowAgent")).length;
      await click(await bannerOf(notification), Clutter.BUTTON_SECONDARY);
      await waitFor("the quake on quill", quakeOnQuill(asked));
      await waitFor("the quake to show", shown);
      await waitFor("the secondary-clicked notification to leave", none);
      expect(
        sessionWindowOpens().length === opened + 2,
        "a secondary click opens no session window",
      );

      // The quake shows quill's session, which an older quake says; the wait notifies all the same.
      await setAgents([{ ...QUILL, revision: 17, shown: true }]);
      notification = await waitFor(
        "a notification while the quake shows its session",
        only,
      );
      await shell("Hide");
      await waitFor("the quake to hide", hidden);
      const dateMenu = Main.panel.statusArea.dateMenu;
      dateMenu.menu.open();
      const row = await waitFor("its row in the notification list", () =>
        viewsOf(notification, dateMenu.menu.actor).at(0),
      );
      await sleep(500);
      await shoot("attention-notification-list");
      asked = (await calls("ShowAgent")).length;
      await click(row, Clutter.BUTTON_SECONDARY);
      await waitFor("the quake on quill from the list", quakeOnQuill(asked));
      await waitFor("the quake to show", shown);
      await waitFor("the list's notification to leave", none);
      expect(!dateMenu.menu.isOpen, "the notification list closes");
      await shell("Hide");
      await waitFor("the quake to hide", hidden);
      windowTitled(SESSION_WINDOW_TITLE)?.delete(global.get_current_time());
      await setAgents([]);
    },
  );

  await record(
    "a quake without its server keeps its notifications and does not repeat them",
    async () => {
      await setAgents([{ ...ATLAS, revision: 20 }]);
      const [notification] = await waitFor("the notification", () => {
        const posted = mimuxNotifications();
        return posted.length === 1 ? posted : null;
      });
      await setAvailable(false);
      await waitFor("the indicator to hide", () => !indicator().visible);
      expect(
        mimuxNotifications().length === 1 &&
          mimuxNotifications()[0] === notification,
        "the notification stays while the quake cannot say",
      );
      await setAvailable(true);
      await waitFor("the indicator again", () => indicator().visible);
      await sleep(300);
      expect(
        mimuxNotifications().length === 1 &&
          mimuxNotifications()[0] === notification,
        "the same wait is not notified again",
      );
      notification.destroy();
      await setAvailable(false);
      await setAvailable(true);
      await sleep(300);
      expect(
        mimuxNotifications().length === 0,
        "a dismissed wait is not notified again after the quake comes back",
      );
      await setAgents([]);
    },
  );

  await record(
    "a refused answer says so and lets its wait notify again",
    async () => {
      const atlas = { ...ATLAS, revision: 6 };
      await setAgents([atlas]);
      const [notification] = await waitFor("the notification", () => {
        const posted = mimuxNotifications();
        return posted.length === 1 ? posted : null;
      });
      await standIn("RefuseNextAnswer");
      invoke(notification, "Allow once");
      const refusal = await waitFor("the refusal", () =>
        mimuxNotifications().find(
          (posted) => posted.title === "Couldn't answer",
        ),
      );
      expect(
        refusal.body ===
          "atlas on gus: the agent's wait changed since that request was made",
        `names the session and why: ${refusal.body}`,
      );
      await sleep(300);
      await shoot("attention-refused");
      expect(await hidden(), "a refusal raises nothing");
      refusal.destroy();
      await setAgents([atlas, QUILL]);
      await waitFor("the wait notified again", () =>
        mimuxNotifications().some((posted) => posted.title.includes("atlas")),
      );
      for (const posted of mimuxNotifications()) {
        posted.destroy();
      }
      await setAgents([]);
    },
  );
  await record(
    "completed questions are quiet, and the global shortcuts reach a pending session and the inbox",
    async () => {
      const review = { ...QUILL, revision: 91, kind: "review" };
      await setAgents([review]);
      await waitFor("review indicator", () =>
        indicator().accessible_name.includes("1 for review"),
      );
      expect(!mimuxNotifications().length, "review questions do not notify");
      const opened = sessionWindowOpens().length;
      await combo(
        keys,
        Clutter.KEY_Control_L,
        Clutter.KEY_Alt_L,
        Clutter.KEY_space,
      );
      expectOpens(await openAfter("shortcut to quill", opened), "quill");
      await combo(
        keys,
        Clutter.KEY_Control_L,
        Clutter.KEY_Alt_L,
        Clutter.KEY_i,
      );
      await waitFor(
        "the inbox shortcut",
        async () =>
          (await calls("Summoned")).at(-1)?.reason === "inbox" &&
          (await shown()),
      );
      await shell("Hide");
      await waitFor("the quake to hide", hidden);
      await setAgents([]);
    },
  );

  await record(
    "skip, snooze, wake and inline answers operate on the selected wait",
    async () => {
      const atlas = { ...ATLAS, revision: 101 };
      const quill = { ...QUILL, revision: 102 };
      await setAgents([atlas, quill]);
      await waitFor(
        "two waiting agents",
        () => indicator().accessible_name === "2 need you",
      );
      await click(indicator(), Clutter.BUTTON_SECONDARY);
      await pressMenu("more");
      await pressMenu("skip");
      await waitFor(
        "quill first",
        () => menuWidgets("row-place")[0]?.text === "quill",
      );
      await pressMenu("more");
      await pressMenu("snooze");
      await waitFor("quill snoozed", () =>
        indicator().accessible_name.includes("1 snoozed"),
      );
      await shoot("attention-snoozed");
      await pressMenu("wake");
      await waitFor(
        "both back",
        () => indicator().accessible_name === "2 need you",
      );
      await pressMenu("answer");
      await waitFor("answer to the exact question", async () =>
        (await calls("AnswerAgent")).some(
          (call) =>
            call.id === QUILL.id &&
            call.revision === quill.revision &&
            call.answer === "option-0",
        ),
      );
      await waitFor(
        "remaining agent",
        () => indicator().accessible_name === "1 needs you",
      );
      const before = (await calls("Summoned")).length;
      await click(indicator(), Clutter.BUTTON_SECONDARY);
      await pressMenu("inbox");
      await waitFor(
        "inbox from the menu",
        async () =>
          (await calls("Summoned"))
            .slice(before)
            .some((call) => call.reason === "inbox") && (await shown()),
      );
      await shell("Hide");
      await waitFor("the quake to hide", hidden);
      await setAgents([]);
      await waitFor("old waits to leave", () => !mimuxNotifications().length);
    },
  );

  await record(
    "one quiet summary follows arrivals while answering and releases the remaining request",
    async () => {
      const review = { ...QUILL, revision: 108, kind: "review" };
      const atlas = { ...ATLAS, revision: 109 };
      const lumen = { ...LUMEN, revision: 110 };
      await setAgents([review]);
      await waitFor("review", () => indicator().visible);
      await click(indicator(), Clutter.BUTTON_SECONDARY);
      await waitFor("menu open", () => indicator().menu.isOpen);
      await setAgents([review, atlas]);
      const summary = await waitFor("quiet summary", () =>
        mimuxNotifications().find((n) => n.title === "1 needs you"),
      );
      await setAgents([review, atlas, lumen]);
      await waitFor(
        "summary updated",
        () =>
          summary.title === "2 need you" && mimuxNotifications().length === 1,
      );
      await setAgents([review, lumen]);
      await waitFor(
        "already answered agent removed",
        () => summary.body === "lumen",
      );
      indicator().menu.close();
      await waitFor("the remaining notification", () =>
        mimuxNotifications().some((n) => n.title.includes("lumen")),
      );
      await setAgents([]);
      await waitFor("summary cleared", () => !mimuxNotifications().length);
    },
  );
}

/**
 * Copies from mimux-gui's terminal, as GNOME's other applications receive them. On Wayland,
 * Mutter drops a client's own write while it lacks keyboard focus or input newer than another
 * application's copy, which the second and third checks recreate.
 */
async function copyChecks(record, keys) {
  // The run's private home, so no trigger outlives its run.
  const trigger = `${GLib.get_home_dir()}/copy-trigger`;
  const terminalWindow = () =>
    global.display
      .list_all_windows()
      .find(
        (window) =>
          window.get_gtk_application_id() === "io.github.mimux.Gui.DevTerminal",
      );
  const copied = async (clipboard, primary) =>
    (await clipboardText(St.ClipboardType.CLIPBOARD)) === clipboard &&
    (await clipboardText(St.ClipboardType.PRIMARY)) === primary;

  await record("mimux-gui's copy binding copies a selection", async () => {
    const config = `${GLib.get_home_dir()}/ghostty.conf`;
    GLib.file_set_contents(config, "");
    launch(
      `${realGui} dev-terminal --config ${config} -- sh ${harness}/copy-program.sh ${trigger}`,
    );
    const terminal = await waitFor(
      "mimux-gui's terminal",
      terminalWindow,
      20_000,
    );
    // GNOME does not focus a window that opens while another window has focus.
    Main.activateWindow(terminal, global.get_current_time());
    await waitFor(
      "the terminal's focus",
      () => global.display.focus_window === terminal,
    );
    // The program's line reaches the terminal before Ctrl+Shift+A selects it.
    await sleep(2000);
    await combo(
      keys,
      Clutter.KEY_Control_L,
      Clutter.KEY_Shift_L,
      Clutter.KEY_a,
    );
    await combo(
      keys,
      Clutter.KEY_Control_L,
      Clutter.KEY_Shift_L,
      Clutter.KEY_c,
    );
    await waitFor("the selection in both selections", async () => {
      const clipboard = await clipboardText(St.ClipboardType.CLIPBOARD);
      const primary = await clipboardText(St.ClipboardType.PRIMARY);
      return (
        clipboard?.includes("copy-binding-text") &&
        primary?.includes("copy-binding-text")
      );
    });
  });

  await record(
    "mimux-gui copies a program's text while another window has focus",
    async () => {
      launch(`gjs -m ${harness}/other-window.js`);
      const other = await waitFor("the other window", () =>
        windowTitled("Other window"),
      );
      Main.activateWindow(other, global.get_current_time());
      await waitFor(
        "the other window's focus",
        () => global.display.focus_window === other,
      );
      GLib.file_set_contents(`${trigger}.1`, "");
      await waitFor("the program's copies", () =>
        copied("program-clipboard-1", "program-primary-1"),
      );
    },
  );

  await record(
    "mimux-gui copies a program's text after another application copied",
    async () => {
      const terminal = terminalWindow();
      Main.activateWindow(terminal, global.get_current_time());
      await waitFor(
        "the terminal's focus",
        () => global.display.focus_window === terminal,
      );
      await tap(keys, Clutter.KEY_Shift_L);
      launch(`gjs -m ${harness}/other-window.js`, {
        MIMUX_CHECK_COPY: "copying-window-text",
      });
      const copying = await waitFor("the copying window", () =>
        windowTitled("Copying window"),
      );
      await waitFor(
        "the copying window's focus",
        () => global.display.focus_window === copying,
      );
      await tap(keys, Clutter.KEY_c);
      await waitFor(
        "the copying window's copy",
        async () =>
          (await clipboardText(St.ClipboardType.CLIPBOARD)) ===
          "copying-window-text",
      );
      // Focus returns without input to the terminal, as after Alt+Tab or the quake's shortcut.
      Main.activateWindow(terminal, global.get_current_time());
      await waitFor(
        "the terminal's focus",
        () => global.display.focus_window === terminal,
      );
      GLib.file_set_contents(`${trigger}.2`, "");
      await waitFor("the program's copies", () =>
        copied("program-clipboard-2", "program-primary-2"),
      );
      copying.delete(global.get_current_time());
      terminal.delete(global.get_current_time());
    },
  );
}

/**
 * Scrolls mimux-gui's terminal as Mutter delivers a mouse wheel and a touchpad, counting the rows
 * each scroll moves in the wheel reports a program receives. Mutter sends a wheel's notches, whole
 * or a high-resolution wheel's fractions, as Wayland's `axis_value120`, and a touchpad's motion as
 * surface pixels.
 */
async function scrollChecks(record) {
  // Ghostty's default `mouse-scroll-multiplier`, which an empty configuration keeps.
  const ROWS_PER_NOTCH = 3;
  // mimux-gui multiplies a touchpad's pixels by ten, as Ghostty's GTK runtime does.
  const TOUCHPAD_PIXELS_PER_SURFACE_PIXEL = 10;
  // The run's private home, so the log does not outlive its run.
  const log = `${GLib.get_home_dir()}/scroll-log`;
  GLib.file_set_contents(log, "");
  const read = () => new TextDecoder().decode(GLib.file_get_contents(log)[1]);
  const reports = (button) => read().split(`\x1b[<${button};`).length - 1;
  // Each wheel report, button 64 up and 65 down, stands for one row.
  const rowsUp = () => reports(64) - reports(65);
  const scrolled = async (scroll) => {
    const before = rowsUp();
    await scroll();
    await sleep(300);
    return rowsUp() - before;
  };
  const mouse = pointer();
  const wheel = (direction) =>
    mouse.notify_discrete_scroll(now(), direction, Clutter.ScrollSource.WHEEL);
  // Mutter sends a continuous wheel scroll of `dy` as an `axis_value120` of 12 * dy.
  const wheelEighth = () =>
    mouse.notify_scroll_continuous(
      now(),
      0,
      -1.25,
      Clutter.ScrollSource.WHEEL,
      Clutter.ScrollFinishFlags.NONE,
    );
  const swipe = (dy, finish = Clutter.ScrollFinishFlags.NONE) =>
    mouse.notify_scroll_continuous(
      now(),
      0,
      dy,
      Clutter.ScrollSource.FINGER,
      finish,
    );
  let terminal = null;
  let cellHeight = 0;

  await record(
    "mimux-gui's terminal reports the pointer to a program",
    async () => {
      const config = `${GLib.get_home_dir()}/ghostty.conf`;
      GLib.file_set_contents(config, "");
      launch(
        `${realGui} dev-terminal --config ${config} -- sh ${harness}/scroll-program.sh ${log}`,
      );
      terminal = await waitFor(
        "mimux-gui's terminal",
        () =>
          global.display
            .list_all_windows()
            .find(
              (window) =>
                window.get_gtk_application_id() ===
                "io.github.mimux.Gui.DevTerminal",
            ),
        20_000,
      );
      Main.activateWindow(terminal, global.get_current_time());
      // The terminal answers the cell size request with `CSI 6 ; height ; width t`.
      cellHeight = await waitFor(
        "the terminal's cell size",
        () => Number(read().split("\x1b[6;")[1]?.split(";")[0] ?? 0),
        10_000,
      );
      // A wheel report needs the pointer's cell, which the terminal learns from motion.
      const frame = frameOf(terminal);
      mouse.notify_absolute_motion(now(), frame.x - 20, frame.y - 20);
      let step = 0;
      await waitFor("a motion report", () => {
        step += 1;
        mouse.notify_absolute_motion(
          now(),
          frame.x + frame.width / 2 + step,
          frame.y + frame.height / 2 + step,
        );
        return reports(35) > 0;
      });
    },
  );

  await record(
    "a wheel notch scrolls mimux-gui's terminal by its rows",
    async () => {
      const up = await scrolled(() => wheel(Clutter.ScrollDirection.UP));
      expect(up === ROWS_PER_NOTCH, `a notch up moved ${up} rows`);
      const down = await scrolled(() => wheel(Clutter.ScrollDirection.DOWN));
      expect(down === -ROWS_PER_NOTCH, `a notch down moved ${down} rows`);
    },
  );

  await record(
    "a high-resolution wheel's eighths of a notch add up to a notch's rows",
    async () => {
      const eighths = [];
      for (let eighth = 0; eighth < 8; eighth++) {
        eighths.push(await scrolled(wheelEighth));
      }
      const rows = eighths.reduce((sum, moved) => sum + moved, 0);
      expect(
        eighths[0] === 0 && rows === ROWS_PER_NOTCH,
        `the eighths moved ${eighths} rows`,
      );
    },
  );

  await record(
    "a touchpad scrolls mimux-gui's terminal by its pixels, and a wheel by rows after it",
    async () => {
      const rowsFor = (pixels) =>
        Math.trunc((pixels * TOUCHPAD_PIXELS_PER_SURFACE_PIXEL) / cellHeight);
      const short = await scrolled(() => swipe(-5));
      expect(short === rowsFor(5), `5 px moved ${short} rows`);
      const long = await scrolled(() => swipe(-20));
      expect(long === rowsFor(20), `20 px moved ${long} rows`);
      await scrolled(() => swipe(0, Clutter.ScrollFinishFlags.VERTICAL));
      const notch = await scrolled(() => wheel(Clutter.ScrollDirection.UP));
      expect(
        notch === ROWS_PER_NOTCH,
        `a notch after the touchpad moved ${notch} rows`,
      );
      terminal.delete(global.get_current_time());
    },
  );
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
