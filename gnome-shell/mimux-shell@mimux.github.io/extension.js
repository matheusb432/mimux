// Mimux's GNOME Shell extension: docks, shows, and hides the quake terminal, keeps the Ask window
// out of the window lists while hidden and shows it when it asks, and copies mimux-gui's text. The quake's policy lives in mimux-gui, which serves it as
// `io.github.mimux.Quake1`; the extension executes it and serves `io.github.mimux.Shell1` for the
// quake, the Ask window, mimux-gui's copies, the CLI, and scripts.

import Gio from "gi://Gio";
import GLib from "gi://GLib";
import Meta from "gi://Meta";
import Shell from "gi://Shell";
import St from "gi://St";

import { Extension } from "resource:///org/gnome/shell/extensions/extension.js";
import * as Main from "resource:///org/gnome/shell/ui/main.js";

import { AskWindows } from "./ask.js";
import { AttentionPresenter } from "./attention.js";
import {
  openSessionCommandline,
  UNAVAILABLE_ATTENTION,
} from "./policy/attention.js";
import { delay, MonitorConnectors } from "./monitors.js";
import { CopySelection, copyRequest } from "./policy/copy.js";
import {
  applicationObjectPath,
  defaultQuakeId,
  isAskApplicationId,
  QUAKE_ID_NAMESPACE,
  quakePort,
  sessionWindowApplicationIdBeside,
} from "./policy/quake-id.js";
import { QuakeState } from "./policy/toggle.js";
import { QuakeController } from "./quake.js";

/** The contract version `Shell1` and `Quake1` share. */
const CONTRACT_VERSION = 1;
const SHELL_PATH = "/io/github/mimux/Shell";
const SHELL_INTERFACE_XML = `<node>
  <interface name="io.github.mimux.Shell1">
    <property name="Version" type="u" access="read"/>
    <property name="Build" type="s" access="read"/>
    <property name="State" type="s" access="read"/>
    <property name="AttentionQuake" type="s" access="read"/>
    <method name="Toggle"><arg type="a{sv}" direction="in" name="options"/></method>
    <method name="Show"><arg type="a{sv}" direction="in" name="options"/></method>
    <method name="Hide"><arg type="a{sv}" direction="in" name="options"/></method>
    <method name="Copy"><arg type="a{sv}" direction="in" name="options"/></method>
    <signal name="StateChanged">
      <arg type="s" name="application_id"/>
      <arg type="s" name="state"/>
    </signal>
  </interface>
</node>`;
/** How long after login the quake starts hidden, so it does not compete with it. */
const PRELAUNCH_DELAY_MS = 3000;
/** How long a window's application id may take to arrive, as on Wayland after its creation. */
const IDENTITY_WAIT_MS = 2000;

function applicationIdOf(window) {
  return (
    window.get_gtk_application_id() ??
    window.get_wm_class_instance() ??
    window.get_wm_class()
  );
}

function stringOption(options, key) {
  const value = options?.[key];
  return value instanceof GLib.Variant ? value.unpack() : (value ?? null);
}

export default class MimuxShell extends Extension {
  enable() {
    this._settings = this.getSettings();
    this._monitors = new MonitorConnectors();
    this._quakes = new Map();
    this._askWindows = new AskWindows();
    this._identities = new Map();
    this._prelaunchTimer = 0;
    this._startupSignal = 0;
    this._service = null;
    this._defaultId = this._readDefaultQuakeId();
    this._attention = new AttentionPresenter({
      settings: this._settings,
      uuid: this.uuid,
      openInSessionWindow: (entry) => this._openInSessionWindow(entry),
      openInbox: () => this._defaultQuake()?.show("inbox"),
      showInQuake: (id) => this._defaultQuake()?.showAgent(id),
      answer: (entry, key, refused) =>
        this._defaultQuake()?.answerAgent(entry, key, refused),
    });
    this._followFocusedTab();
    this._defaultIdSignals = [
      [
        this._settings,
        this._settings.connect("changed::port", () =>
          this._defaultQuakeMayHaveChanged(),
        ),
      ],
      [
        Shell.AppSystem.get_default(),
        Shell.AppSystem.get_default().connect("installed-changed", () =>
          this._defaultQuakeMayHaveChanged(),
        ),
      ],
    ];

    this._displaySignals = [
      global.display.connect("window-created", (_display, window) =>
        this._trackWindow(window, { fresh: true }),
      ),
      global.display.connect("notify::focus-window", () => {
        this._followFocusedTab();
        for (const quake of this._quakes.values()) {
          quake.focusChanged();
        }
      }),
      global.display.connect("grab-op-begin", (_display, window) => {
        for (const quake of this._quakes.values()) {
          quake.grabBegan(window);
        }
      }),
      global.display.connect("grab-op-end", (_display, window) => {
        for (const quake of this._quakes.values()) {
          quake.grabEnded(window);
        }
      }),
    ];
    this._nameSubscription = Gio.DBus.session.signal_subscribe(
      "org.freedesktop.DBus",
      "org.freedesktop.DBus",
      "NameOwnerChanged",
      "/org/freedesktop/DBus",
      QUAKE_ID_NAMESPACE,
      Gio.DBusSignalFlags.MATCH_ARG0_NAMESPACE,
      (_connection, _sender, _path, _interface, _signal, parameters) => {
        const [name, , owner] = parameters.deepUnpack();
        this._nameChanged(name, owner !== "");
      },
    );
    this._readRunningQuakes();
    for (const window of global.display.list_all_windows()) {
      this._trackWindow(window, { fresh: false });
    }

    const modes = Shell.ActionMode.NORMAL | Shell.ActionMode.OVERVIEW;
    Main.wm.addKeybinding(
      "toggle-shortcut",
      this._settings,
      Meta.KeyBindingFlags.IGNORE_AUTOREPEAT,
      modes,
      () => this._defaultQuake()?.toggle(),
    );
    Main.wm.addKeybinding(
      "waiting-agent-shortcut",
      this._settings,
      Meta.KeyBindingFlags.IGNORE_AUTOREPEAT,
      modes,
      () => this._defaultQuake()?.show("waiting-agent"),
    );

    Main.wm.addKeybinding(
      "pending-shortcut",
      this._settings,
      Meta.KeyBindingFlags.IGNORE_AUTOREPEAT,
      modes,
      () => this._attention.openPending(),
    );
    Main.wm.addKeybinding(
      "inbox-shortcut",
      this._settings,
      Meta.KeyBindingFlags.IGNORE_AUTOREPEAT,
      modes,
      () => this._defaultQuake()?.show("inbox"),
    );

    this._service = Gio.DBusExportedObject.wrapJSObject(
      SHELL_INTERFACE_XML,
      this._serviceImplementation(),
    );
    this._service.export(Gio.DBus.session, SHELL_PATH);
    this._announceAttentionQuake();

    if (Main.layoutManager._startingUp) {
      this._startupSignal = Main.layoutManager.connect(
        "startup-complete",
        () => {
          Main.layoutManager.disconnect(this._startupSignal);
          this._startupSignal = 0;
          this._schedulePrelaunch();
        },
      );
    } else {
      this._schedulePrelaunch();
    }
  }

  disable() {
    Main.wm.removeKeybinding("pending-shortcut");
    Main.wm.removeKeybinding("inbox-shortcut");
    Main.wm.removeKeybinding("toggle-shortcut");
    Main.wm.removeKeybinding("waiting-agent-shortcut");
    for (const [object, signal] of this._defaultIdSignals) {
      object.disconnect(signal);
    }
    // The quake holds the phone's pushes only while this shows its attention.
    this._service.emit_property_changed(
      "AttentionQuake",
      new GLib.Variant("s", ""),
    );
    this._service.flush();
    this._service.unexport();
    this._service = null;
    if (this._startupSignal) {
      Main.layoutManager.disconnect(this._startupSignal);
    }
    if (this._prelaunchTimer) {
      GLib.Source.remove(this._prelaunchTimer);
    }
    for (const signal of this._displaySignals) {
      global.display.disconnect(signal);
    }
    Gio.DBus.session.signal_unsubscribe(this._nameSubscription);
    for (const window of this._identities.keys()) {
      this._forgetIdentity(window);
    }
    for (const quake of this._quakes.values()) {
      quake.destroy();
    }
    this._quakes.clear();
    this._askWindows.destroy();
    this._askWindows = null;
    this._forgetFocusedTab();
    this._attention.destroy();
    this._attention = null;
    this._monitors.destroy();
    this._monitors = null;
    this._settings = null;
  }

  // Quakes, by application id.

  _quake(applicationId) {
    let quake = this._quakes.get(applicationId);
    if (!quake) {
      quake = new QuakeController({
        applicationId,
        monitors: this._monitors,
        isDefault: (id) => id === this._defaultQuakeId(),
        onStateChanged: (changed) => this._stateChanged(changed),
        onAttentionChanged: (changed) => this._attentionChanged(changed),
      });
      this._quakes.set(applicationId, quake);
    }
    return quake;
  }

  /** The quake the shortcuts summon and whose attention shows, or null while none is installed. */
  _defaultQuakeId() {
    return this._defaultId;
  }

  _readDefaultQuakeId() {
    const installedIds = Gio.AppInfo.get_all().map(
      (info) => info.get_id() ?? "",
    );
    return defaultQuakeId({
      configuredPort: this._settings.get_uint("port"),
      installedIds,
    });
  }

  /** Follows the default quake to another port or entry, with its state and attention. */
  _defaultQuakeMayHaveChanged() {
    const id = this._readDefaultQuakeId();
    if (id === this._defaultId) {
      return;
    }
    this._defaultId = id;
    this._attention.resetPort();
    this._followFocusedTab();
    this._announceAttentionQuake();
    if (id === null) {
      this._attention?.setAttention(UNAVAILABLE_ATTENTION);
      return;
    }
    const quake = this._quake(id);
    this._attentionChanged(quake);
    this._stateChanged(quake);
  }

  _announceAttentionQuake() {
    if (this._service === null) {
      return;
    }
    this._service.emit_property_changed(
      "AttentionQuake",
      new GLib.Variant("s", this._defaultId ?? ""),
    );
  }

  /** The quake the shortcuts summon, or null while no quake entry is installed. */
  _defaultQuake() {
    const id = this._defaultQuakeId();
    if (id === null) {
      console.warn(
        "mimux-shell: no quake to summon; start the Mimux session window once to register it",
      );
      return null;
    }
    return this._quake(id);
  }

  _readRunningQuakes() {
    Gio.DBus.session.call(
      "org.freedesktop.DBus",
      "/org/freedesktop/DBus",
      "org.freedesktop.DBus",
      "ListNames",
      null,
      null,
      Gio.DBusCallFlags.NONE,
      -1,
      null,
      (connection, result) => {
        if (this._settings === null) {
          return;
        }
        const [names] = connection.call_finish(result).deepUnpack();
        for (const name of names) {
          if (quakePort(name) !== null) {
            this._nameChanged(name, true);
          }
        }
      },
    );
  }

  _nameChanged(name, owned) {
    if (quakePort(name) === null) {
      return;
    }
    const quake = this._quake(name);
    if (owned) {
      quake.nameAppeared();
    } else {
      quake.nameVanished();
    }
  }

  // Windows: each window of a quake's application goes to that quake, and each Ask window to the
  // Ask windows.

  _trackWindow(window, { fresh }) {
    const id = applicationIdOf(window);
    if (this._routeWindow(window, id, { fresh })) {
      return;
    }
    if (id !== null || this._identities.has(window)) {
      return;
    }
    // Wayland clients name their application just after Mutter creates their window.
    const identified = () => {
      const named = applicationIdOf(window);
      if (named === null) {
        return;
      }
      this._forgetIdentity(window);
      this._routeWindow(window, named, { fresh });
    };
    this._identities.set(window, {
      signals: [
        window.connect("notify::gtk-application-id", identified),
        window.connect("notify::gtk-window-object-path", identified),
        window.connect("notify::wm-class", identified),
        window.connect("unmanaged", () => this._forgetIdentity(window)),
      ],
      timer: delay(IDENTITY_WAIT_MS, () => {
        this._identities.get(window).timer = 0;
        this._forgetIdentity(window);
      }),
    });
  }

  /** Hands `window` to its quake or the Ask windows, and says whether either took it. */
  _routeWindow(window, applicationId, { fresh }) {
    if (quakePort(applicationId) !== null) {
      this._quake(applicationId).considerWindow(window, { fresh });
      return true;
    }
    if (isAskApplicationId(applicationId)) {
      this._askWindows.adopt(window, applicationId);
      return true;
    }
    return false;
  }

  _forgetIdentity(window) {
    const identity = this._identities.get(window);
    if (!identity) {
      return;
    }
    this._identities.delete(window);
    for (const signal of identity.signals) {
      window.disconnect(signal);
    }
    if (identity.timer) {
      GLib.Source.remove(identity.timer);
    }
  }

  // Startup.

  _schedulePrelaunch() {
    this._prelaunchTimer = delay(PRELAUNCH_DELAY_MS, () => {
      this._prelaunchTimer = 0;
      const id = this._defaultQuakeId();
      if (id !== null && this._quake(id).state === QuakeState.ABSENT) {
        this._quake(id).launch("hidden");
      }
    });
  }

  // The default quake's agents that need the owner.

  _forgetFocusedTab() {
    if (this._focusedActions) {
      for (const signal of this._focusedSignals) {
        this._focusedActions.disconnect(signal);
      }
      this._focusedActions = null;
    }
    this._attention.setFocusedTab(null);
  }

  // The same context action that the Ask window reads. Follow it while the
  // window has focus so ordinary tab switches also change the dot's target.
  _followFocusedTab() {
    this._forgetFocusedTab();
    const window = global.display.focus_window;
    const quake = this._defaultQuakeId();
    if (!window || !quake) {
      return;
    }
    const id = applicationIdOf(window);
    if (id !== quake && id !== sessionWindowApplicationIdBeside(quake)) {
      return;
    }
    const actions = Gio.DBusActionGroup.get(
      Gio.DBus.session,
      window.get_gtk_unique_bus_name() ?? id,
      applicationObjectPath(id),
    );
    const update = () => {
      const state = actions.get_action_state("context");
      const [, host, session] =
        state?.get_type_string() === "(bsss)" ? state.deepUnpack() : [];
      this._attention.setFocusedTab(
        session ? { host, session } : null,
        id === quake,
      );
    };
    this._focusedActions = actions;
    this._focusedSignals = [
      actions.connect("action-added::context", update),
      actions.connect("action-state-changed::context", update),
    ];
    update();
  }

  /**
   * Shows `entry`'s session in the session window on the default quake's port through
   * `mimux-gui open`, launched from that window's entry with an activation token so the window
   * comes forward; `mimux-gui open` shows a session outside every project in the quake instead.
   * Without that entry, it shows the quake on the session.
   */
  _openInSessionWindow(entry) {
    const applicationId = sessionWindowApplicationIdBeside(
      this._defaultQuakeId(),
    );
    const info =
      applicationId === null
        ? null
        : Shell.AppSystem.get_default()
            .lookup_app(`${applicationId}.desktop`)
            ?.get_app_info();
    if (!info) {
      console.warn(
        `mimux-shell: no launcher entry for the session window ${applicationId}; showing ${entry.session} in the quake`,
      );
      this._defaultQuake()?.showAgent(entry.id);
      return;
    }
    try {
      Gio.AppInfo.create_from_commandline(
        openSessionCommandline(info.get_commandline(), entry),
        info.get_name(),
        Gio.AppInfoCreateFlags.SUPPORTS_STARTUP_NOTIFICATION,
      ).launch(
        [],
        global.create_app_launch_context(global.get_current_time(), -1),
      );
    } catch (error) {
      console.warn(
        `mimux-shell: opening ${entry.session} in ${applicationId}: ${error.message}`,
      );
    }
  }

  _attentionChanged(quake) {
    if (quake.applicationId !== this._defaultQuakeId()) {
      return;
    }
    this._attention?.setAttention(
      quake.state === QuakeState.ABSENT
        ? UNAVAILABLE_ATTENTION
        : quake.attention,
    );
  }

  // io.github.mimux.Shell1

  _stateChanged(quake) {
    if (this._service === null || this._service === undefined) {
      return;
    }
    this._service.emit_signal(
      "StateChanged",
      new GLib.Variant("(ss)", [quake.applicationId, quake.state]),
    );
    if (quake.applicationId === this._defaultQuakeId()) {
      this._service.emit_property_changed(
        "State",
        new GLib.Variant("s", quake.state),
      );
    }
  }

  _quakeFor(options) {
    const id = stringOption(options, "application-id");
    if (id === null) {
      return this._defaultQuake();
    }
    if (quakePort(id) === null) {
      throw new Error(`${id} names no quake`);
    }
    return this._quake(id);
  }

  _serviceImplementation() {
    const extension = this;
    return {
      get Version() {
        return CONTRACT_VERSION;
      },
      get Build() {
        return extension.metadata["mimux-build"] ?? "source";
      },
      get AttentionQuake() {
        return extension._defaultQuakeId() ?? "";
      },
      get State() {
        const id = extension._defaultQuakeId();
        return id === null
          ? QuakeState.ABSENT
          : (extension._quakes.get(id)?.state ?? QuakeState.ABSENT);
      },
      Toggle(options) {
        extension._quakeFor(options)?.toggle();
      },
      Show(options) {
        const id = stringOption(options, "application-id");
        if (isAskApplicationId(id)) {
          extension._askWindows.show(id);
          return;
        }
        extension
          ._quakeFor(options)
          ?.show(stringOption(options, "reason") ?? "request");
      },
      Hide(options) {
        extension._quakeFor(options)?.hide();
      },
      Copy(options) {
        const { text, selection } = copyRequest({
          text: stringOption(options, "text"),
          selection: stringOption(options, "selection"),
        });
        St.Clipboard.get_default().set_text(
          selection === CopySelection.PRIMARY
            ? St.ClipboardType.PRIMARY
            : St.ClipboardType.CLIPBOARD,
          text,
        );
      },
    };
  }
}
