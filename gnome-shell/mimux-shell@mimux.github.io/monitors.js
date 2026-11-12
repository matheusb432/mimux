// Monitor connectors, such as `DP-1`, by monitor index, which key the size the quake remembers on
// each monitor. Mutter 46 exposes no index-to-connector lookup in GI, so this reads Mutter's
// DisplayConfig and matches its logical monitors to the shell's by position.

import Gio from "gi://Gio";
import GLib from "gi://GLib";

import * as Main from "resource:///org/gnome/shell/ui/main.js";

const DISPLAY_CONFIG_NAME = "org.gnome.Mutter.DisplayConfig";
const DISPLAY_CONFIG_PATH = "/org/gnome/Mutter/DisplayConfig";
const CALL_TIMEOUT_MS = 2000;

export class MonitorConnectors {
  #connectors = new Map();
  #signal;
  #cancellable = new Gio.Cancellable();

  constructor() {
    this.#signal = Main.layoutManager.connect("monitors-changed", () =>
      this.#refresh(),
    );
    this.#refresh();
  }

  destroy() {
    this.#cancellable.cancel();
    Main.layoutManager.disconnect(this.#signal);
  }

  /** The connector of the monitor at `index`, or a stand-in naming the index until known. */
  connectorFor(index) {
    return this.#connectors.get(index) ?? `monitor-${index}`;
  }

  #refresh() {
    Gio.DBus.session.call(
      DISPLAY_CONFIG_NAME,
      DISPLAY_CONFIG_PATH,
      DISPLAY_CONFIG_NAME,
      "GetCurrentState",
      null,
      null,
      Gio.DBusCallFlags.NO_AUTO_START,
      CALL_TIMEOUT_MS,
      this.#cancellable,
      (connection, result) => {
        try {
          const [, , logicalMonitors] = connection
            .call_finish(result)
            .recursiveUnpack();
          this.#connectors = connectorsByIndex(logicalMonitors);
        } catch (error) {
          if (!error.matches?.(Gio.IOErrorEnum, Gio.IOErrorEnum.CANCELLED)) {
            console.warn(
              `mimux-shell: monitor connectors unknown: ${error.message}`,
            );
          }
        }
      },
    );
  }
}

function connectorsByIndex(logicalMonitors) {
  const connectors = new Map();
  for (const [x, y, , , , specs] of logicalMonitors) {
    const index = Main.layoutManager.monitors.findIndex(
      (monitor) => monitor.x === x && monitor.y === y,
    );
    const connector = specs[0]?.[0];
    if (index >= 0 && typeof connector === "string") {
      connectors.set(index, connector);
    }
  }
  return connectors;
}

export function delay(milliseconds, callback) {
  return GLib.timeout_add(GLib.PRIORITY_DEFAULT, milliseconds, () => {
    callback();
    return GLib.SOURCE_REMOVE;
  });
}
