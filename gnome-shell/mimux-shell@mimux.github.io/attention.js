// The agents that need the owner, as the default quake's `Attention` lists them, on GNOME's
// desktop: a count in the top bar with a menu of the waiting sessions, a notification per wait
// with its answers, and a glow on the hidden quake's docked edge, which takes no input. Decisions
// come from `policy/attention.js`; nothing here raises a window or takes focus unless the owner
// picks an entry, clicks a notification, or chooses its Open.

import Clutter from "gi://Clutter";
import Gio from "gi://Gio";
import GObject from "gi://GObject";
import Pango from "gi://Pango";
import St from "gi://St";

import * as Main from "resource:///org/gnome/shell/ui/main.js";
import * as MessageTray from "resource:///org/gnome/shell/ui/messageTray.js";
import * as PanelMenu from "resource:///org/gnome/shell/ui/panelMenu.js";
import * as PopupMenu from "resource:///org/gnome/shell/ui/popupMenu.js";

import {
  AttentionMark,
  EMPTY_ATTENTION,
  EntryTarget,
  entryTarget,
  glowRect,
  glowView,
  hasNewWait,
  indicatorView,
  menuRows,
  notificationContent,
  planNotifications,
  refusalContent,
  waitKey,
} from "./policy/attention.js";

const SOURCE_TITLE = "Mimux";
const SOURCE_ICON = "utilities-terminal-symbolic";
/** One pulse of the glow, in and out. */
const GLOW_PULSE_MS = 1400;
/** How many times the glow pulses when it appears or a new wait arrives, before it stays solid. */
const GLOW_PULSES = 3;

function countLabel(count) {
  return count === 1 ? "1 needs you" : `${count} need you`;
}

/** Why the quake refused an answer, without D-Bus's remote error prefix. */
function refusalReason(error) {
  if (typeof error?.matches === "function") {
    Gio.DBusError.strip_remote_error(error);
  }
  return error?.message ?? "";
}

/** The pointer button that made `event`, or null for a key or no event. */
function pointerButton(event) {
  const type = event?.type();
  return type === Clutter.EventType.BUTTON_PRESS ||
    type === Clutter.EventType.BUTTON_RELEASE
    ? event.get_button()
    : null;
}

/** The secondary button's bit, which GNOME 51 names `SECONDARY` and earlier GNOME `THREE`. */
const SECONDARY_BUTTON_MASK = St.ButtonMask.SECONDARY ?? St.ButtonMask.THREE;

/**
 * Calls `onClick` when the owner clicks one of the views GNOME Shell builds for `notification`,
 * its banner and its row in the notification list, with the secondary button, in place of the
 * view's own click, which activates the notification. GNOME Shell offers no hook for those views;
 * each passes itself as the owner of the signals it connects on its notification, which is where
 * this finds them, so a GNOME Shell that stops doing so leaves only the secondary click without
 * effect.
 */
function addSecondaryClickToViews(notification, onClick) {
  const connectObject = notification.connectObject;
  const views = new WeakSet();
  notification.connectObject = function (...args) {
    const view = args.at(-1);
    if (
      view instanceof St.Button &&
      view.notification === notification &&
      !views.has(view)
    ) {
      views.add(view);
      view.button_mask |= SECONDARY_BUTTON_MASK;
      view.connect("clicked", (_view, button) => {
        if (button === Clutter.BUTTON_SECONDARY) {
          GObject.signal_stop_emission_by_name(view, "clicked");
          onClick();
        }
      });
    }
    return connectObject.apply(this, args);
  };
}

function markClass(mark) {
  return mark === AttentionMark.FAILED
    ? "mimux-attention-failed"
    : "mimux-attention-waiting";
}

/**
 * Shows one quake's attention. `openInSessionWindow(entry)` shows that entry's session in the
 * session window, `showInQuake(id)` shows the quake on it, and `answer(entry, key, refused)`
 * answers it through the quake, calling `refused(error)` when the quake did not.
 */
export class AttentionPresenter {
  #settings;
  #openInSessionWindow;
  #showInQuake;
  #answer;
  #attention = EMPTY_ATTENTION;
  #quake = { hidden: false, edge: "right", monitor: null };
  #button = null;
  #dot = null;
  #count = null;
  #source = null;
  /** Each entry's notification, by entry id, with the revision it shows. */
  #notifications = new Map();
  #seen = new Set();
  #glow = null;
  /** The waits the glow showed when it last rendered, so a new one pulses it again. */
  #glowWaits = new Set();
  #signals = [];
  #settingsSignal = 0;
  #destroyed = false;

  constructor({ settings, uuid, openInSessionWindow, showInQuake, answer }) {
    this.#settings = settings;
    this.#openInSessionWindow = openInSessionWindow;
    this.#showInQuake = showInQuake;
    this.#answer = answer;
    this.#addButton(uuid);
    this.#settingsSignal = settings.connect(
      "changed::indicator-always-visible",
      () => this.#render(),
    );
    this.#signals.push([
      global.display,
      global.display.connect("in-fullscreen-changed", () => this.#renderGlow()),
    ]);
    this.#signals.push([
      Main.layoutManager,
      Main.layoutManager.connect("monitors-changed", () => this.#renderGlow()),
    ]);
    this.#signals.push([
      global.display,
      global.display.connect("workareas-changed", () => this.#renderGlow()),
    ]);
    this.#signals.push([
      St.Settings.get(),
      St.Settings.get().connect("notify::enable-animations", () =>
        this.#renderGlow(),
      ),
    ]);
    this.#render();
  }

  destroy() {
    this.#destroyed = true;
    this.#settings.disconnect(this.#settingsSignal);
    for (const [object, signal] of this.#signals) {
      object.disconnect(signal);
    }
    this.#signals = [];
    for (const id of this.#notifications.keys()) {
      this.#withdraw(id);
    }
    this.#source?.destroy();
    this.#source = null;
    this.#glow?.destroy();
    this.#glow = null;
    this.#button?.destroy();
    this.#button = null;
  }

  /**
   * The quake's attention changed. While it is unavailable, as from an absent quake, the top bar
   * and the glow show none and the notifications stay as they are.
   */
  setAttention(attention) {
    this.#attention = attention;
    this.#render();
  }

  /** Where the quake docks and whether it is hidden, which the glow follows. */
  setQuake({ hidden, edge, monitor }) {
    this.#quake = { hidden, edge, monitor };
    this.#renderGlow();
  }

  /** Shows `entry`'s session in `target`, an `EntryTarget`. */
  #show(entry, target) {
    if (target === EntryTarget.QUAKE) {
      this.#showInQuake(entry.id);
    } else {
      this.#openInSessionWindow(entry);
    }
  }

  #render() {
    this.#renderButton();
    this.#renderNotifications();
    this.#renderGlow();
  }

  // The top bar.

  #addButton(uuid) {
    const button = new PanelMenu.Button(0.0, "Mimux agents", false);
    const box = new St.BoxLayout({ style_class: "mimux-attention-indicator" });
    this.#dot = new St.Label({
      text: "●",
      y_align: Clutter.ActorAlign.CENTER,
      style_class: "mimux-attention-dot",
    });
    this.#count = new St.Label({
      text: "0",
      y_align: Clutter.ActorAlign.CENTER,
      style_class: "mimux-attention-count",
    });
    box.add_child(this.#dot);
    box.add_child(this.#count);
    button.add_child(box);
    Main.panel.addToStatusArea(`${uuid}-attention`, button);
    this.#button = button;
  }

  #renderButton() {
    const view = indicatorView({
      attention: this.#attention,
      alwaysVisible: this.#settings.get_boolean("indicator-always-visible"),
    });
    const button = this.#button;
    button.visible = view.visible;
    this.#count.text = `${view.count}`;
    for (const name of ["mimux-attention-waiting", "mimux-attention-failed"]) {
      button.remove_style_class_name(name);
    }
    if (view.mark !== AttentionMark.NONE) {
      button.add_style_class_name(markClass(view.mark));
    }
    button.accessible_name = countLabel(view.count);
    const menu = button.menu;
    menu.removeAll();
    const rows = menuRows(this.#attention);
    const entries = new Map(
      this.#attention.entries.map((entry) => [entry.id, entry]),
    );
    menu.addMenuItem(
      new PopupMenu.PopupMenuItem(
        rows.length === 0 ? "Nothing needs you" : countLabel(rows.length),
        { reactive: false },
      ),
    );
    for (const row of rows) {
      const item = new PopupMenu.PopupBaseMenuItem({
        style_class: "mimux-attention-row",
      });
      const lines = new St.BoxLayout({ x_expand: true });
      // GNOME 48 replaces `vertical` with `orientation`, which GNOME 51 keeps alone.
      if ("orientation" in lines) {
        lines.orientation = Clutter.Orientation.VERTICAL;
      } else {
        lines.vertical = true;
      }
      lines.add_child(
        new St.Label({
          text: row.place,
          style_class: row.failed
            ? "mimux-attention-row-place mimux-attention-failed"
            : "mimux-attention-row-place mimux-attention-waiting",
        }),
      );
      const ask = new St.Label({
        text: row.ask,
        style_class: "mimux-attention-row-ask",
      });
      ask.clutter_text.ellipsize = Pango.EllipsizeMode.END;
      lines.add_child(ask);
      item.add_child(lines);
      item.connect("activate", (_item, event) =>
        this.#show(entries.get(row.id), entryTarget(pointerButton(event))),
      );
      menu.addMenuItem(item);
    }
  }

  // Notifications.

  #renderNotifications() {
    const plan = planNotifications({
      attention: this.#attention,
      notified: new Map(
        [...this.#notifications].map(([id, { revision, answerTyped }]) => [
          id,
          { revision, answerTyped },
        ]),
      ),
      seen: this.#seen,
    });
    this.#seen = plan.seen;
    for (const id of plan.withdraw) {
      this.#withdraw(id);
    }
    for (const entry of plan.update) {
      this.#update(entry);
    }
    for (const entry of plan.post) {
      this.#post(entry);
    }
  }

  #ensureSource() {
    if (this.#source !== null) {
      return this.#source;
    }
    const source = new MessageTray.Source({
      title: SOURCE_TITLE,
      iconName: SOURCE_ICON,
    });
    source.connect("destroy", () => {
      if (this.#source === source) {
        this.#source = null;
      }
    });
    Main.messageTray.add(source);
    this.#source = source;
    return source;
  }

  #post(entry) {
    const source = this.#ensureSource();
    const content = notificationContent(entry);
    const notification = new MessageTray.Notification({
      source,
      title: content.title,
      body: content.body,
    });
    this.#addActions(notification, entry, content.actions);
    this.#connectClicks(notification, entry);
    notification.connect("destroy", () => {
      if (this.#notifications.get(entry.id)?.notification === notification) {
        this.#notifications.delete(entry.id);
      }
    });
    this.#notifications.set(entry.id, {
      revision: entry.revision,
      answerTyped: entry.answerTyped,
      notification,
    });
    source.addNotification(notification);
  }

  /**
   * Shows what `entry` says now on its posted notification, in place, so no new banner pops up:
   * its body and actions, which drop the answers once an answer was typed into its dialog.
   */
  #update(entry) {
    const posted = this.#notifications.get(entry.id);
    if (posted === undefined) {
      return;
    }
    const content = notificationContent(entry);
    posted.notification.body = content.body;
    posted.notification.clearActions();
    this.#addActions(posted.notification, entry, content.actions);
    posted.answerTyped = entry.answerTyped;
  }

  #addActions(notification, entry, actions) {
    for (const action of actions) {
      notification.addAction(action.label, () => {
        if (action.key === "open") {
          this.#show(entry, EntryTarget.SESSION_WINDOW);
        } else {
          this.#answer(entry, action.key, (error) =>
            this.#answerRefused(entry, error),
          );
        }
      });
    }
  }

  /** Says the quake did not take an answer, and lets the wait notify again. */
  #answerRefused(entry, error) {
    if (this.#destroyed) {
      return;
    }
    this.#seen.delete(waitKey(entry));
    if (this.#notifications.get(entry.id)?.revision === entry.revision) {
      this.#withdraw(entry.id);
    }
    const source = this.#ensureSource();
    const content = refusalContent(entry, refusalReason(error));
    const notification = new MessageTray.Notification({
      source,
      title: content.title,
      body: content.body,
    });
    this.#connectClicks(notification, entry);
    source.addNotification(notification);
  }

  /**
   * A click on `notification` shows `entry`'s session in the session window, and a secondary
   * click in the quake, which then dismisses it as a click does.
   */
  #connectClicks(notification, entry) {
    notification.connect("activated", () =>
      this.#show(entry, EntryTarget.SESSION_WINDOW),
    );
    addSecondaryClickToViews(notification, () => {
      Main.panel.closeCalendar();
      this.#show(entry, EntryTarget.QUAKE);
      notification.destroy(MessageTray.NotificationDestroyedReason.DISMISSED);
    });
  }

  #withdraw(id) {
    const posted = this.#notifications.get(id);
    if (posted === undefined) {
      return;
    }
    this.#notifications.delete(id);
    posted.notification.destroy(
      MessageTray.NotificationDestroyedReason.SOURCE_CLOSED,
    );
  }

  // The glow on the hidden quake's edge, which takes no input: clicks and hovers reach the window
  // beneath it.

  #renderGlow() {
    const monitorIndex =
      this.#quake.monitor ?? global.display.get_primary_monitor();
    const monitor = Main.layoutManager.monitors[monitorIndex];
    const view = glowView({
      attention: this.#attention,
      quakeHidden: this.#quake.hidden,
      fullscreen: monitor?.inFullscreen === true,
      animations: St.Settings.get().enable_animations,
    });
    if (!view.visible || monitor === undefined) {
      this.#hideGlow();
      return;
    }
    const glow = this.#ensureGlow();
    const workArea = Main.layoutManager.getWorkAreaForMonitor(monitorIndex);
    const rect = glowRect({
      workArea: {
        x: workArea.x,
        y: workArea.y,
        width: workArea.width,
        height: workArea.height,
      },
      edge: this.#quake.edge,
    });
    glow.set_position(rect.x, rect.y);
    glow.set_size(rect.width, rect.height);
    for (const name of ["mimux-attention-waiting", "mimux-attention-failed"]) {
      glow.remove_style_class_name(name);
    }
    glow.add_style_class_name(markClass(view.mark));
    const appeared = !glow.visible;
    const newWait = hasNewWait(this.#attention, this.#glowWaits);
    this.#glowWaits = new Set(this.#attention.entries.map(waitKey));
    if (appeared) {
      glow.show();
    }
    if (!view.pulse) {
      glow.remove_all_transitions();
      glow.opacity = 255;
      return;
    }
    if (appeared || newWait) {
      this.#pulse(glow);
    }
  }

  /** Pulses `glow` a few times from solid, then leaves it solid. */
  #pulse(glow) {
    glow.remove_all_transitions();
    glow.opacity = 255;
    glow.ease({
      opacity: 110,
      duration: GLOW_PULSE_MS / 2,
      mode: Clutter.AnimationMode.EASE_IN_OUT_SINE,
      repeatCount: GLOW_PULSES * 2 - 1,
      autoReverse: true,
      onStopped: () => {
        glow.opacity = 255;
      },
    });
  }

  #ensureGlow() {
    if (this.#glow !== null) {
      return this.#glow;
    }
    const glow = new St.Widget({
      style_class: "mimux-attention-glow",
      reactive: false,
      visible: false,
    });
    // Untracked by the layout manager, so it never joins the input region that GNOME Shells with
    // X11 support give tracked chrome; above every window, as top chrome is.
    Main.layoutManager.uiGroup.add_child(glow);
    this.#glow = glow;
    return glow;
  }

  #hideGlow() {
    this.#glowWaits = new Set();
    if (this.#glow === null) {
      return;
    }
    this.#glow.remove_all_transitions();
    this.#glow.hide();
  }
}
