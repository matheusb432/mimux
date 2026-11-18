// The extension's end of one quake's `io.github.mimux.Quake1`: its properties, kept current from
// `PropertiesChanged`, and its methods. The quake serves it on its GApplication name.

import Gio from "gi://Gio";
import GLib from "gi://GLib";

import { decodeAttention, UNAVAILABLE_ATTENTION } from "./policy/attention.js";
import { decodePlacement, DEFAULT_PLACEMENT } from "./policy/placement.js";
import { applicationObjectPath } from "./policy/quake-id.js";

const INTERFACE = "io.github.mimux.Quake1";
const PROPERTIES_INTERFACE = "org.freedesktop.DBus.Properties";
const READ_TIMEOUT_MS = 2000;
const NO_WINDOW = "/";

export class QuakeLink {
  #name;
  #path;
  #subscription;
  #cancellable = new Gio.Cancellable();
  #onChanged;
  version = 0;
  windowPath = NO_WINDOW;
  placement = DEFAULT_PLACEMENT;
  pinned = false;
  attention = UNAVAILABLE_ATTENTION;

  /** `onChanged(names)` runs after properties changed, with their names. */
  constructor(applicationId, onChanged) {
    this.#name = applicationId;
    this.#path = applicationObjectPath(applicationId);
    this.#onChanged = onChanged;
    this.#subscription = Gio.DBus.session.signal_subscribe(
      applicationId,
      PROPERTIES_INTERFACE,
      "PropertiesChanged",
      this.#path,
      INTERFACE,
      Gio.DBusSignalFlags.NONE,
      (_connection, _sender, _path, _interface, _signal, parameters) => {
        const [, changed] = parameters.recursiveUnpack();
        this.#apply(changed);
      },
    );
  }

  destroy() {
    this.#cancellable.cancel();
    Gio.DBus.session.signal_unsubscribe(this.#subscription);
  }

  /** Forgets what an exited quake served. */
  reset() {
    this.version = 0;
    this.windowPath = NO_WINDOW;
    this.placement = DEFAULT_PLACEMENT;
    this.pinned = false;
    this.attention = UNAVAILABLE_ATTENTION;
  }

  /** Reads every property again, as after the quake started serving them. */
  refresh() {
    this.#call(
      PROPERTIES_INTERFACE,
      "GetAll",
      new GLib.Variant("(s)", [INTERFACE]),
      READ_TIMEOUT_MS,
      (reply) => {
        if (reply !== null) {
          this.#apply(reply.recursiveUnpack()[0]);
        }
      },
    );
  }

  /**
   * Answers the wait `entry` shows with the answer `key` it lists, calling `refused(error)`
   * when the quake refuses it or does not answer.
   */
  answerAgent(entry, key, refused) {
    this.#call(
      INTERFACE,
      "AnswerAgent",
      new GLib.Variant("(a{sv})", [
        {
          id: new GLib.Variant("s", entry.id),
          revision: new GLib.Variant("t", entry.revision),
          answer: new GLib.Variant("s", key),
        },
      ]),
      READ_TIMEOUT_MS,
      (_reply, error) => {
        if (error !== null) {
          refused(error);
        }
      },
    );
  }

  /**
   * Asks the quake to show the session of the entry `id`, then calls `done(supported)`, false
   * when the quake predates `ShowAgent`.
   */
  showAgent(id, done) {
    this.#call(
      INTERFACE,
      "ShowAgent",
      new GLib.Variant("(a{sv})", [{ id: new GLib.Variant("s", id) }]),
      READ_TIMEOUT_MS,
      (_reply, error) =>
        done(
          !(
            error?.matches?.(Gio.DBusError, Gio.DBusError.UNKNOWN_METHOD) ??
            false
          ),
        ),
    );
  }

  resizedTo({ connector, width, height }) {
    this.#call(
      INTERFACE,
      "ResizedTo",
      new GLib.Variant("(a{sv})", [
        {
          connector: new GLib.Variant("s", connector),
          width: new GLib.Variant("d", width),
          height: new GLib.Variant("d", height),
        },
      ]),
      READ_TIMEOUT_MS,
      () => {},
    );
  }

  summoned(reason) {
    this.#call(
      INTERFACE,
      "Summoned",
      new GLib.Variant("(a{sv})", [{ reason: new GLib.Variant("s", reason) }]),
      READ_TIMEOUT_MS,
      () => {},
    );
  }

  #apply(changed) {
    const names = Object.keys(changed);
    if (typeof changed.Version === "number") {
      this.version = changed.Version;
    }
    if (typeof changed.WindowPath === "string") {
      this.windowPath = changed.WindowPath;
    }
    if (changed.Placement !== undefined) {
      this.placement = decodePlacement(changed.Placement);
    }
    if (typeof changed.Pinned === "boolean") {
      this.pinned = changed.Pinned;
    }
    if (changed.Attention !== undefined) {
      this.attention = decodeAttention(changed.Attention);
    }
    if (this.version === 0 && !names.includes("Version")) {
      // The quake changed a property before this read the rest, as right after it started.
      this.refresh();
    }
    if (names.length > 0) {
      this.#onChanged(names);
    }
  }

  #call(iface, method, parameters, timeoutMs, callback) {
    Gio.DBus.session.call(
      this.#name,
      this.#path,
      iface,
      method,
      parameters,
      null,
      Gio.DBusCallFlags.NO_AUTO_START,
      timeoutMs,
      this.#cancellable,
      (connection, result) => {
        let reply = null;
        let failure = null;
        try {
          reply = connection.call_finish(result);
        } catch (error) {
          if (error.matches?.(Gio.IOErrorEnum, Gio.IOErrorEnum.CANCELLED)) {
            return;
          }
          failure = error;
          // A quake that just took its name serves its interface a moment later.
          const notYetServed =
            error.matches?.(Gio.DBusError, Gio.DBusError.UNKNOWN_OBJECT) ||
            error.matches?.(Gio.DBusError, Gio.DBusError.INVALID_ARGS);
          if (!notYetServed) {
            console.warn(
              `mimux-shell: ${this.#name} ${method}: ${error.message}`,
            );
          }
        }
        callback(reply, failure);
      },
    );
  }
}
