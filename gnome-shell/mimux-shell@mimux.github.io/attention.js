// The agents that need the owner, as the default quake's `Attention` lists them, on GNOME's
// desktop: a count in the top bar with a menu of the waiting sessions, a notification per wait
// with its answers. Decisions come from `policy/attention.js`.

import Clutter from "gi://Clutter";
import Gio from "gi://Gio";
import GObject from "gi://GObject";
import GLib from "gi://GLib";
import St from "gi://St";

import * as Main from "resource:///org/gnome/shell/ui/main.js";
import * as MessageTray from "resource:///org/gnome/shell/ui/messageTray.js";
import * as PanelMenu from "resource:///org/gnome/shell/ui/panelMenu.js";
import { renderAttentionMenu } from "./attention-menu.js";
import { AttentionQueue } from "./policy/attention-queue.js";
import { delivery, quietWhileAnswering } from "./policy/attention-delivery.js";
import { delay } from "./monitors.js";

import { AttentionPreview } from "./attention-preview.js";
import {
  AttentionMark,
  EMPTY_ATTENTION,
  EntryTarget,
  entryTarget,
  indicatorClick,
  indicatorEntry,
  indicatorView,
  placeLabel,
  notificationContent,
  planNotifications,
  refusalContent,
  waitKey,
} from "./policy/attention.js";

const SOURCE_TITLE = "Mimux";
const SOURCE_ICON = "utilities-terminal-symbolic";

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
  #queue = new AttentionQueue();
  #view = this.#queue.view(EMPTY_ATTENTION, 0);
  #wakeTimer = 0;
  #openInbox;
  #quakeFocused = false;
  #summary = null;
  #summaryNotification = null;
  #reviews;
  #button = null;
  #preview;
  #focusedTab = null;
  #dot = null;
  #count = null;
  #source = null;
  /** Each entry's notification, by entry id, with the revision it shows. */
  #notifications = new Map();
  #seen = new Set();
  #settingsSignal = 0;
  #destroyed = false;

  constructor({
    settings,
    uuid,
    openInSessionWindow,
    showInQuake,
    openInbox,
    answer,
  }) {
    this.#settings = settings;
    this.#openInSessionWindow = openInSessionWindow;
    this.#showInQuake = showInQuake;
    this.#openInbox = openInbox;
    this.#answer = answer;
    this.#addButton(uuid);
    this.#settingsSignal = settings.connect(
      "changed::indicator-always-visible",
      () => this.#render(),
    );
    this.#render();
  }

  destroy() {
    this.#destroyed = true;
    this.#cancelWake();
    this.#settings.disconnect(this.#settingsSignal);
    for (const id of this.#notifications.keys()) {
      this.#withdraw(id);
    }
    this.#source?.destroy();
    this.#source = null;
    this.#preview.destroy();
    this.#button?.destroy();
    this.#button = null;
  }

  /**
   * The quake's attention changed. While it is unavailable, as from an absent quake, the top bar
   * shows none and the notifications stay as they are.
   */
  setAttention(attention) {
    this.#attention = attention;
    this.#render();
  }

  setFocusedTab(tab, quakeFocused = false) {
    this.#focusedTab = tab;
    this.#quakeFocused = quakeFocused;
    this.#preview.setEntry(indicatorEntry(this.#view, tab));
    this.#renderNotifications();
  }

  openPending() {
    const entry = indicatorEntry(this.#view, this.#focusedTab);
    if (entry) {
      this.#button.menu.close();
      this.#openInSessionWindow(entry);
    }
  }

  resetPort() {
    this.#queue = new AttentionQueue();
    this.#seen.clear();
    this.setAttention(EMPTY_ATTENTION);
  }

  /** Shows `entry`'s session in `target`, an `EntryTarget`. */
  #show(entry, target) {
    if (target === EntryTarget.QUAKE) {
      this.#showInQuake(entry.id);
    } else {
      this.#openInSessionWindow(entry);
    }
  }

  #cancelWake() {
    if (this.#wakeTimer) {
      GLib.Source.remove(this.#wakeTimer);
      this.#wakeTimer = 0;
    }
  }

  #render() {
    this.#cancelWake();
    const now = Date.now();
    this.#view = this.#queue.view(this.#attention, now);
    if (this.#view.nextWakeMs !== null) {
      this.#wakeTimer = delay(this.#view.nextWakeMs - now, () => {
        this.#wakeTimer = 0;
        this.#render();
      });
    }
    this.#renderButton();
    this.#renderNotifications();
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
    this.#reviews = new St.Label({
      y_align: Clutter.ActorAlign.CENTER,
      style_class: "mimux-attention-quiet",
    });
    box.add_child(this.#reviews);
    button.add_child(box);
    this.#preview = new AttentionPreview(button);
    button.menu.connect("open-state-changed", (_menu, open) => {
      if (this.#destroyed) return;
      if (open) this.#renderMenu();
      this.#renderNotifications();
    });
    // GNOME 51's PanelMenu gesture runs before captured events. Older shells
    // toggle the menu in the button's event handler.
    button._clickGesture?.set_enabled(false);
    button.connect("captured-event", (_button, event) => {
      if (event.type() === Clutter.EventType.TOUCH_BEGIN) {
        button.menu.toggle();
        return Clutter.EVENT_STOP;
      }
      if (event.type() !== Clutter.EventType.BUTTON_PRESS) {
        return Clutter.EVENT_PROPAGATE;
      }
      const action = indicatorClick(
        this.#view,
        event.get_button(),
        this.#focusedTab,
      );
      if (action.toggleMenu) {
        button.menu.toggle();
      } else if (action.open) {
        button.menu.close();
        this.#show(action.open, action.target);
      }
      return Clutter.EVENT_STOP;
    });
    Main.panel.addToStatusArea(`${uuid}-attention`, button);
    this.#button = button;
  }

  #renderButton() {
    const view = indicatorView({
      ...this.#view,
      alwaysVisible: this.#settings.get_boolean("indicator-always-visible"),
    });
    const button = this.#button;
    button.visible = view.visible;
    this.#preview.setEntry(indicatorEntry(this.#view, this.#focusedTab));
    const asleep = this.#view.snoozed.length;
    const quietOnly = !view.count && (view.reviews || asleep);
    this.#dot.visible = !quietOnly;
    this.#count.visible = !quietOnly;
    this.#count.text = `${view.count}`;
    this.#reviews.text = view.reviews
      ? `? ${view.reviews}`
      : quietOnly
        ? `◷ ${asleep}`
        : "";
    this.#reviews.visible = this.#reviews.text !== "";
    for (const name of ["mimux-attention-waiting", "mimux-attention-failed"]) {
      button.remove_style_class_name(name);
    }
    if (view.mark !== AttentionMark.NONE) {
      button.add_style_class_name(markClass(view.mark));
    }
    button.accessible_name = [
      countLabel(view.count),
      view.reviews && `${view.reviews} for review`,
      asleep && `${asleep} snoozed`,
    ]
      .filter(Boolean)
      .join(", ");
    this.#renderMenu();
  }

  #renderMenu() {
    renderAttentionMenu(this.#button.menu, {
      entries: this.#view.entries,
      snoozed: this.#view.snoozed,
      show: (entry, button) => this.#show(entry, entryTarget(button)),
      answer: (entry, key) =>
        this.#answer(entry, key, (error) => this.#answerRefused(entry, error)),
      skip: (entry) => {
        this.#queue.skip(entry);
        this.#render();
      },
      snooze: (entry, minutes) => {
        this.#queue.snooze(entry, minutes, Date.now());
        this.#seen.delete(waitKey(entry));
        this.#render();
      },
      wake: (entry) => {
        this.#queue.wake(entry);
        this.#render();
      },
      openInbox: this.#openInbox,
    });
  }

  // Notifications.

  #renderNotifications() {
    if (!this.#attention.available || this.#destroyed) return;
    const entries = this.#view.entries.filter(
      (entry) => entry.kind !== "review",
    );
    const quiet = quietWhileAnswering({
      entries,
      seen: this.#seen,
      menuOpen: this.#button.menu.isOpen,
      inboxOpen: this.#attention.inboxOpen,
      quakeFocused: this.#quakeFocused,
      focusedTab: this.#focusedTab,
    });
    const plan = planNotifications({
      attention: { entries, available: true },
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
    const batch = delivery({
      entries,
      post: plan.post,
      quiet,
      summary: this.#summary,
    });
    this.#renderSummary(batch.summary);
    for (const entry of batch.post) {
      this.#post(entry);
    }
  }

  #renderSummary(summary) {
    const previous = this.#summary;
    if (previous?.quiet !== summary?.quiet) {
      this.#summaryNotification?.destroy(
        MessageTray.NotificationDestroyedReason.SOURCE_CLOSED,
      );
      this.#summaryNotification = null;
    }
    this.#summary = summary;
    if (!summary) return;
    const title = countLabel(summary.entries.length);
    const body = summary.entries.map(placeLabel).join(" · ");
    if (this.#summaryNotification) {
      this.#summaryNotification.title = title;
      this.#summaryNotification.body = body;
      return;
    }
    const source = this.#ensureSource();
    const notification = new MessageTray.Notification({
      source,
      title,
      body,
      urgency: summary.quiet
        ? MessageTray.Urgency.LOW
        : MessageTray.Urgency.NORMAL,
    });
    notification.connect("activated", this.#openInbox);
    notification.connect("destroy", () => {
      if (this.#summaryNotification === notification) {
        this.#summaryNotification = null;
        if (!summary.quiet) this.#summary = null;
      }
    });
    this.#summaryNotification = notification;
    source.addNotification(notification);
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
}
