// One quake's window in the shell: adopting it, docking it, sliding it in and out, hiding it when
// focus leaves, remembering its resizes, and launching it. Decisions come from `policy/`; this
// carries them out on Mutter's window.

import Clutter from "gi://Clutter";
import Gio from "gi://Gio";
import GLib from "gi://GLib";
import Meta from "gi://Meta";
import Shell from "gi://Shell";
import St from "gi://St";

import * as Main from "resource:///org/gnome/shell/ui/main.js";

import { delay } from "./monitors.js";
import {
  autohideAfterRelease,
  autohideExpires,
  autohideStarts,
} from "./policy/autohide.js";
import {
  failuresAfterExit,
  LAUNCH_WAIT_MS,
  relaunchDelayMs,
} from "./policy/launch.js";
import {
  chooseMonitor,
  usableMonitor,
  dockRect,
  innerSide,
  monitorClip,
  resizeShares,
  sizeFor,
  slideDurationMs,
  slideOffset,
} from "./policy/placement.js";
import {
  hideAction,
  QuakeState,
  showAction,
  toggleAction,
} from "./policy/toggle.js";
import { QuakeLink } from "./quake-link.js";
import {
  hideFromWindowLists,
  minimizeUnlisted,
  showInWindowLists,
} from "./window-lists.js";

/** How long a window of the quake's application may wait for the quake to name it. */
const CANDIDATE_WAIT_MS = 1500;
/** How long a new window may take to draw before it is docked anyway. */
const FIRST_FRAME_WAIT_MS = 2000;
const SHADOW_PX = 24;
/** How long a show waits for the window to reach its docked frame. */
const PLACED_WAIT_MS = 150;
const BUTTON_POLL_MS = 100;
const BUTTON_WAIT_MS_MAX = 60_000;
const BACKGROUND_ACTION = "background";
const BUTTONS_MASK =
  Clutter.ModifierType.BUTTON1_MASK |
  Clutter.ModifierType.BUTTON2_MASK |
  Clutter.ModifierType.BUTTON3_MASK;

function nowMs() {
  return GLib.get_monotonic_time() / 1000;
}

function rectOf(rectangle) {
  return {
    x: rectangle.x,
    y: rectangle.y,
    width: rectangle.width,
    height: rectangle.height,
  };
}

/** Shows the on-screen display on one monitor; GNOME 51 moves that from `show` to `showOne`. */
function showOsdOn(monitor, icon, label) {
  const osd = Main.osdWindowManager;
  if (typeof osd.showOne === "function") {
    osd.showOne(monitor, icon, label);
  } else {
    osd.show(monitor, icon, label);
  }
}
export class QuakeController {
  #applicationId;
  #monitors;
  #isDefault;
  #onStateChanged;
  #onAttentionChanged;
  #link;
  #state = QuakeState.ABSENT;
  #window = null;
  #windowSignals = [];
  #actorSignals = [];
  #shadow = null;
  /** Windows of the quake's application waiting for the quake to name its window. */
  #candidates = new Map();
  /** What the window's first show does: `hidden` after a background start, else `shown`. */
  #intent = null;
  #pendingReason = null;
  #launchTimer = 0;
  #relaunchTimer = 0;
  #failures = 0;
  #adoptedAtMs = null;
  #monitor = null;
  #autohideTimer = 0;
  #buttonTimer = 0;
  #grabSize = null;

  constructor({
    applicationId,
    monitors,
    isDefault,
    onStateChanged,
    onAttentionChanged,
  }) {
    this.#applicationId = applicationId;
    this.#monitors = monitors;
    this.#isDefault = isDefault;
    this.#onStateChanged = onStateChanged;
    this.#onAttentionChanged = onAttentionChanged;
    this.#link = new QuakeLink(applicationId, (names) =>
      this.#linkChanged(names),
    );
  }

  get applicationId() {
    return this.#applicationId;
  }

  get state() {
    return this.#state;
  }

  get window() {
    return this.#window;
  }

  /** The agents that need the owner, as the quake last listed them. */
  get attention() {
    return this.#link.attention;
  }

  /** The edge the quake docks to and the monitor it docks on, or null before it docked. */
  get dock() {
    return { edge: this.#link.placement.edge, monitor: this.#monitor };
  }

  destroy() {
    for (const timer of [
      this.#launchTimer,
      this.#relaunchTimer,
      this.#autohideTimer,
      this.#buttonTimer,
    ]) {
      if (timer) {
        GLib.Source.remove(timer);
      }
    }
    this.#launchTimer = this.#relaunchTimer = 0;
    this.#autohideTimer = this.#buttonTimer = 0;
    for (const window of this.#candidates.keys()) {
      this.#releaseCandidate(window);
    }
    this.#release();
    this.#link.destroy();
  }

  // The quake's process, through its bus name.

  nameAppeared() {
    this.#cancelRelaunch();
    this.#link.refresh();
    if (this.#state === QuakeState.ABSENT) {
      this.#setState(QuakeState.LAUNCHING);
      this.#waitForWindow();
    }
  }

  nameVanished() {
    const ranMs =
      this.#adoptedAtMs === null ? null : nowMs() - this.#adoptedAtMs;
    this.#link.reset();
    this.#onAttentionChanged(this);
    this.#release();
    this.#clearLaunchTimer();
    this.#setState(QuakeState.ABSENT);
    if (this.#isDefault(this.#applicationId)) {
      this.#failures = failuresAfterExit({ failures: this.#failures, ranMs });
      this.#scheduleRelaunch();
    }
  }

  // Windows of the quake's application.

  /**
   * A normal window of the quake's application; docks it once the quake names it. A `fresh`
   * window was just created and has not drawn, as opposed to one that ran before the extension.
   */
  considerWindow(window, { fresh }) {
    if (window === this.#window || this.#candidates.has(window)) {
      return;
    }
    if (
      window.get_window_type() !== Meta.WindowType.NORMAL ||
      window.get_transient_for() !== null
    ) {
      return;
    }
    if (this.#names(window)) {
      this.#adopt(window, { fresh });
      return;
    }
    if (this.#window !== null) {
      return;
    }
    const actor = window.get_compositor_private();
    // A new window stays transparent while it waits, so the quake does not flash undocked.
    if (actor && fresh) {
      actor.opacity = 0;
      Main.wm.skipNextEffect(actor);
    }
    this.#candidates.set(window, {
      fresh,
      timer: delay(CANDIDATE_WAIT_MS, () => {
        this.#candidates.get(window).timer = 0;
        this.#releaseCandidate(window);
      }),
      // GNOME 51 learns a window's class before its GTK object path, so a quake that named its
      // window first is told about the path only through the window.
      pathSignal: window.connect("notify::gtk-window-object-path", () => {
        if (this.#candidates.has(window) && this.#names(window)) {
          this.#adopt(window, { fresh });
        }
      }),
    });
    if (this.#link.version === 0) {
      this.#link.refresh();
    }
  }

  #names(window) {
    const path = this.#link.windowPath;
    return path !== "/" && window.get_gtk_window_object_path() === path;
  }

  #releaseCandidate(window) {
    const { fresh, timer, pathSignal } = this.#candidates.get(window);
    if (timer) {
      GLib.Source.remove(timer);
    }
    window.disconnect(pathSignal);
    this.#candidates.delete(window);
    const actor = window.get_compositor_private();
    if (actor && fresh) {
      actor.opacity = 255;
    }
  }

  #adopt(window, { fresh }) {
    for (const candidate of this.#candidates.keys()) {
      this.#releaseCandidate(candidate);
    }
    this.#window = window;
    this.#adoptedAtMs = nowMs();
    this.#clearLaunchTimer();
    window.stick();
    hideFromWindowLists(window);
    this.#keepAboveWhilePinned();
    this.#windowSignals = [
      window.connect("unmanaged", () => {
        this.#release();
        this.#setState(
          this.#link.version > 0 ? QuakeState.LAUNCHING : QuakeState.ABSENT,
        );
      }),
      window.connect("notify::minimized", () => this.#minimizedChanged()),
      window.connect("size-changed", () => this.#updateShadow()),
    ];
    const actor = window.get_compositor_private();
    this.#addShadow(actor);
    if (fresh && actor) {
      this.#firstShow(actor);
      return;
    }
    if (window.minimized) {
      this.#setState(QuakeState.HIDDEN);
    } else {
      this.#dockOn(window.get_monitor());
      this.#setState(QuakeState.SHOWN);
    }
  }

  /** Docks a new window once it drew: hidden after a background start, else sliding in. */
  #firstShow(actor) {
    actor.opacity = 0;
    Main.wm.skipNextEffect(actor);
    let timer = 0;
    let signal = 0;
    const shown = () => {
      if (signal) {
        actor.disconnect(signal);
        signal = 0;
      }
      if (timer) {
        GLib.Source.remove(timer);
        timer = 0;
      }
      if (this.#window === null) {
        return;
      }
      const intent = this.#intent ?? "shown";
      this.#intent = null;
      if (intent === "hidden") {
        this.#dockOn(this.#targetMonitor());
        Main.wm.skipNextEffect(actor);
        minimizeUnlisted(this.#window);
        actor.opacity = 255;
        this.#setState(QuakeState.HIDDEN);
      } else {
        this.#setState(QuakeState.HIDDEN);
        this.#slideIn(this.#pendingReason ?? "request");
      }
      this.#pendingReason = null;
    };
    signal = actor.connect("first-frame", shown);
    timer = delay(FIRST_FRAME_WAIT_MS, () => {
      timer = 0;
      shown();
    });
    this.#actorSignals.push([
      actor,
      () => {
        if (signal) {
          actor.disconnect(signal);
        }
        if (timer) {
          GLib.Source.remove(timer);
        }
      },
    ]);
  }

  #release() {
    const window = this.#window;
    if (window === null) {
      return;
    }
    this.#cancelAutohide();
    for (const signal of this.#windowSignals) {
      window.disconnect(signal);
    }
    this.#windowSignals = [];
    for (const [, disconnect] of this.#actorSignals) {
      disconnect();
    }
    this.#actorSignals = [];
    const actor = window.get_compositor_private();
    if (actor) {
      actor.remove_all_transitions();
      actor.translation_x = 0;
      actor.translation_y = 0;
      actor.remove_clip();
      actor.opacity = 255;
    }
    this.#shadow?.destroy();
    this.#shadow = null;
    showInWindowLists(window);
    window.unmake_above();
    this.#window = null;
    this.#adoptedAtMs = null;
  }

  #minimizedChanged() {
    const minimized = this.#window.minimized;
    if (minimized && this.#state !== QuakeState.HIDING) {
      this.#cancelAutohide();
      this.#setState(QuakeState.HIDDEN);
    } else if (!minimized && this.#state === QuakeState.HIDDEN) {
      // Something other than the extension showed it, so it still docks where it shows.
      this.#dockOn(this.#window.get_monitor());
      this.#setState(QuakeState.SHOWN);
    }
  }

  // Requests.

  /** The toggle chord or `Shell1.Toggle`. */
  toggle() {
    const action = toggleAction({
      state: this.#state,
      focused: this.#hasFocus(),
    });
    switch (action) {
      case "launch":
        this.launch("shown", "toggle");
        break;
      case "show-when-ready":
        this.#intent = "shown";
        this.#pendingReason = "toggle";
        break;
      case "show":
        this.#slideIn("toggle");
        break;
      case "focus":
        Main.activateWindow(this.#window, global.get_current_time());
        this.#link.summoned("toggle");
        break;
      case "hide":
        this.#slideOut();
        break;
    }
  }

  /** `Shell1.Show` and the waiting-agent chord, which tell the quake why it shows. */
  show(reason) {
    const action = showAction({
      state: this.#state,
      focused: this.#hasFocus(),
    });
    switch (action) {
      case "launch":
        this.launch("shown", reason);
        break;
      case "show-when-ready":
        this.#intent = "shown";
        this.#pendingReason = reason;
        break;
      case "show":
        this.#slideIn(reason);
        break;
      case "focus":
        Main.activateWindow(this.#window, global.get_current_time());
        this.#link.summoned(reason);
        break;
      default:
        this.#link.summoned(reason);
    }
  }

  hide() {
    if (hideAction({ state: this.#state }) === "hide") {
      this.#slideOut();
    }
  }

  /**
   * Shows the quake on the session of the attention entry `id`; a quake that predates
   * `ShowAgent` lands on the agent that waited longest instead.
   */
  showAgent(id) {
    this.#link.showAgent(id, (supported) =>
      this.show(supported ? "request" : "waiting-agent"),
    );
  }

  /**
   * Answers the attention entry `entry` with the answer `key` it lists, calling
   * `refused(error)` when the quake did not take it.
   */
  answerAgent(entry, key, refused) {
    this.#link.answerAgent(entry, key, refused);
  }

  /** Starts the quake through its launcher entry; a background start comes up hidden. */
  launch(intent, reason = "request") {
    if (
      this.#state !== QuakeState.ABSENT &&
      this.#state !== QuakeState.LAUNCHING
    ) {
      return;
    }
    if (this.#state === QuakeState.LAUNCHING) {
      if (intent === "shown") {
        this.#intent = "shown";
        this.#pendingReason = reason;
      }
      return;
    }
    const app = Shell.AppSystem.get_default().lookup_app(
      `${this.#applicationId}.desktop`,
    );
    if (!app) {
      console.warn(
        `mimux-shell: no launcher entry for ${this.#applicationId}; start the session window once to register it`,
      );
      return;
    }
    this.#cancelRelaunch();
    this.#intent = intent;
    this.#pendingReason = reason;
    this.#setState(QuakeState.LAUNCHING);
    try {
      const background =
        intent === "hidden" &&
        app.app_info.list_actions().includes(BACKGROUND_ACTION);
      if (background) {
        app.launch_action(BACKGROUND_ACTION, global.get_current_time(), -1);
      } else {
        app.launch(global.get_current_time(), -1, Shell.AppLaunchGpu.APP_PREF);
      }
    } catch (error) {
      console.warn(
        `mimux-shell: launching ${this.#applicationId}: ${error.message}`,
      );
      this.#setState(QuakeState.ABSENT);
      return;
    }
    this.#waitForWindow();
  }

  #waitForWindow() {
    this.#clearLaunchTimer();
    this.#launchTimer = delay(LAUNCH_WAIT_MS, () => {
      this.#launchTimer = 0;
      if (this.#state !== QuakeState.LAUNCHING) {
        return;
      }
      // The start is slow or failed; it is never killed, only waited for or tried again.
      console.warn(
        `mimux-shell: ${this.#applicationId} showed no window within ${LAUNCH_WAIT_MS / 1000} seconds`,
      );
      if (this.#link.version === 0) {
        this.#setState(QuakeState.ABSENT);
        this.#failures += 1;
        this.#scheduleRelaunch();
      }
    });
  }

  #clearLaunchTimer() {
    if (this.#launchTimer) {
      GLib.Source.remove(this.#launchTimer);
      this.#launchTimer = 0;
    }
  }

  #scheduleRelaunch() {
    this.#cancelRelaunch();
    const waitMs = relaunchDelayMs(this.#failures);
    if (waitMs === null) {
      console.warn(
        `mimux-shell: ${this.#applicationId} failed to start ${this.#failures} times; it starts again on the next toggle`,
      );
      return;
    }
    this.#relaunchTimer = delay(waitMs, () => {
      this.#relaunchTimer = 0;
      if (this.#state === QuakeState.ABSENT) {
        this.launch("hidden");
      }
    });
  }

  #cancelRelaunch() {
    if (this.#relaunchTimer) {
      GLib.Source.remove(this.#relaunchTimer);
      this.#relaunchTimer = 0;
    }
  }

  /** Whether the quake, or a window it opened, has focus. */
  #hasFocus() {
    const focus = global.display.focus_window;
    return (
      focus !== null &&
      this.#window !== null &&
      (focus === this.#window ||
        focus.get_transient_for() === this.#window ||
        focus.get_pid() === this.#window.get_pid())
    );
  }

  // Docking and motion.

  #targetMonitor() {
    const focus = global.display.focus_window;
    return chooseMonitor({
      policy: this.#link.placement.monitor,
      count: global.display.get_n_monitors(),
      primary: global.display.get_primary_monitor(),
      pointer: global.display.get_current_monitor(),
      focused:
        focus !== null && focus !== this.#window ? focus.get_monitor() : null,
    });
  }

  /** `index` when Mutter has that monitor, else its primary, else null while it has none. */
  #usable(index) {
    return usableMonitor(index, {
      count: global.display.get_n_monitors(),
      primary: global.display.get_primary_monitor(),
    });
  }

  /**
   * Docks the window on `index`'s monitor, or the primary when that is gone, and returns its
   * frame there; returns null and leaves the window where it is while Mutter has no monitor.
   */
  #dockOn(index) {
    const monitor = this.#usable(index);
    this.#monitor = monitor;
    return monitor === null ? null : this.#place(monitor);
  }

  /** Moves the window flush with its edge on `monitor`, which Mutter has; returns its frame. */
  #place(monitor) {
    const window = this.#window;
    const placement = this.#link.placement;
    const workArea = rectOf(window.get_work_area_for_monitor(monitor));
    const size = sizeFor(placement, this.#monitors.connectorFor(monitor));
    const rect = dockRect({ workArea, edge: placement.edge, size });
    if (window.is_fullscreen()) {
      window.unmake_fullscreen();
    }
    unmaximize(window);
    window.move_resize_frame(false, rect.x, rect.y, rect.width, rect.height);
    return rect;
  }

  #slideIn(reason) {
    const window = this.#window;
    const actor = window?.get_compositor_private();
    if (!actor) {
      return;
    }
    if (Main.overview.visible) {
      Main.overview.hide();
    }
    const enter = () => {
      if (this.#window !== window || this.#state !== QuakeState.SHOWING) {
        return;
      }
      Main.activateWindow(window, global.get_current_time());
      this.#slide(
        actor,
        { x: 0, y: 0 },
        this.#link.placement.slideInMs,
        true,
        (finished) => {
          if (finished && this.#state === QuakeState.SHOWING) {
            this.#setState(QuakeState.SHOWN);
          }
        },
      );
    };
    const fromHidden = this.#state === QuakeState.HIDDEN;
    this.#setState(QuakeState.SHOWING);
    this.#link.summoned(reason);
    if (!fromHidden) {
      enter();
      return;
    }
    const rect = this.#dockOn(this.#targetMonitor());
    if (rect === null) {
      this.#setState(QuakeState.HIDDEN);
      return;
    }
    // The slide starts from the docked frame, so it waits for a move the client must confirm.
    whenPlaced(window, rect, () => {
      if (this.#window !== window || this.#state !== QuakeState.SHOWING) {
        return;
      }
      const offset = slideOffset({
        edge: this.#link.placement.edge,
        rect,
        monitor: rectOf(global.display.get_monitor_geometry(this.#monitor)),
        marginPx: SHADOW_PX,
      });
      actor.remove_all_transitions();
      actor.translation_x = offset.x;
      actor.translation_y = offset.y;
      actor.opacity = 255;
      Main.wm.skipNextEffect(actor);
      window.unminimize();
      enter();
    });
  }

  #slideOut() {
    const window = this.#window;
    const actor = window?.get_compositor_private();
    if (!actor) {
      return;
    }
    this.#cancelAutohide();
    const monitor = this.#usable(this.#monitor ?? window.get_monitor());
    if (monitor === null) {
      Main.wm.skipNextEffect(actor);
      minimizeUnlisted(window);
      this.#setState(QuakeState.HIDDEN);
      return;
    }
    const offset = slideOffset({
      edge: this.#link.placement.edge,
      rect: rectOf(window.get_frame_rect()),
      monitor: rectOf(global.display.get_monitor_geometry(monitor)),
      marginPx: SHADOW_PX,
    });
    this.#setState(QuakeState.HIDING);
    this.#slide(
      actor,
      offset,
      this.#link.placement.slideOutMs,
      false,
      (finished) => {
        if (!finished || this.#state !== QuakeState.HIDING) {
          return;
        }
        Main.wm.skipNextEffect(actor);
        minimizeUnlisted(window);
        actor.translation_x = 0;
        actor.translation_y = 0;
        this.#setState(QuakeState.HIDDEN);
      },
    );
  }

  /**
   * Eases the window's translation to `target`, clipped to its monitor so the slide never shows
   * on a neighbor; a later slide takes over from wherever this one reached.
   */
  #slide(actor, target, baseMs, entering, done) {
    const index = this.#usable(this.#monitor ?? this.#window.get_monitor());
    const monitor =
      index === null
        ? rectOf(this.#window.get_frame_rect())
        : rectOf(global.display.get_monitor_geometry(index));
    const clip = () => {
      const area = monitorClip({
        monitor,
        actor: { x: actor.x, y: actor.y },
        translation: { x: actor.translation_x, y: actor.translation_y },
      });
      actor.set_clip(area.x, area.y, area.width, area.height);
    };
    const finish = (finished) => {
      actor.disconnect(clipX);
      actor.disconnect(clipY);
      if (finished) {
        actor.remove_clip();
      }
      done(finished);
    };
    const clipX = actor.connect("notify::translation-x", clip);
    const clipY = actor.connect("notify::translation-y", clip);
    clip();
    const duration = slideDurationMs(
      baseMs,
      St.Settings.get().enable_animations,
    );
    if (duration === 0) {
      actor.remove_all_transitions();
      actor.translation_x = target.x;
      actor.translation_y = target.y;
      finish(true);
      return;
    }
    actor.ease({
      translation_x: target.x,
      translation_y: target.y,
      duration,
      mode: entering
        ? Clutter.AnimationMode.EASE_OUT_CUBIC
        : Clutter.AnimationMode.EASE_IN_CUBIC,
      onStopped: (finished) => finish(finished),
    });
  }

  #addShadow(actor) {
    if (!actor) {
      return;
    }
    this.#shadow?.destroy();
    this.#shadow = new St.Widget({
      style_class: `mimux-quake-shadow mimux-quake-shadow-${innerSide(this.#link.placement.edge)}`,
      reactive: false,
    });
    actor.add_child(this.#shadow);
    this.#updateShadow();
  }

  #updateShadow() {
    const shadow = this.#shadow;
    const window = this.#window;
    if (!shadow || !window) {
      return;
    }
    const frame = window.get_frame_rect();
    const buffer = window.get_buffer_rect();
    const x = frame.x - buffer.x;
    const y = frame.y - buffer.y;
    switch (innerSide(this.#link.placement.edge)) {
      case "left":
        shadow.set_position(x - SHADOW_PX, y);
        shadow.set_size(SHADOW_PX, frame.height);
        break;
      case "right":
        shadow.set_position(x + frame.width, y);
        shadow.set_size(SHADOW_PX, frame.height);
        break;
      case "top":
        shadow.set_position(x, y - SHADOW_PX);
        shadow.set_size(frame.width, SHADOW_PX);
        break;
      default:
        shadow.set_position(x, y + frame.height);
        shadow.set_size(frame.width, SHADOW_PX);
    }
  }

  // Focus, autohide, and resizes.

  focusChanged() {
    if (this.#window === null) {
      return;
    }
    if (this.#autohideApplies()) {
      if (!this.#autohideTimer && !this.#buttonTimer) {
        this.#autohideTimer = delay(
          this.#link.placement.autohideDelayMs,
          () => {
            this.#autohideTimer = 0;
            this.#autohideExpired();
          },
        );
      }
    } else {
      this.#cancelAutohide();
    }
  }

  #autohideApplies() {
    const focus = global.display.focus_window;
    const window = this.#window;
    const placement = this.#link.placement;
    return autohideStarts({
      autohide: placement.autohide,
      pinned: this.#link.pinned,
      shown:
        this.#state === QuakeState.SHOWN || this.#state === QuakeState.SHOWING,
      quakeMonitor: window.get_monitor(),
      focus:
        focus === null
          ? null
          : {
              isQuake: focus === window,
              sameProcess: focus.get_pid() === window.get_pid(),
              transientForQuake: focus.get_transient_for() === window,
              monitor: focus.get_monitor(),
              windowClass: focus.get_wm_class(),
              title: focus.get_title(),
              size: rectOf(focus.get_frame_rect()),
            },
    });
  }

  #autohideExpired() {
    const [, , modifiers] = global.get_pointer();
    const action = autohideExpires({
      stillElsewhere: this.#autohideApplies(),
      buttonHeld: (modifiers & BUTTONS_MASK) !== 0,
    });
    if (action === "hide") {
      this.hide();
    } else if (action === "wait-for-release") {
      this.#waitForButtonRelease(nowMs() + BUTTON_WAIT_MS_MAX);
    }
  }

  /** A held button may be a drag dropping onto the quake, so autohide waits for its release. */
  #waitForButtonRelease(deadlineMs) {
    this.#buttonTimer = GLib.timeout_add(
      GLib.PRIORITY_DEFAULT,
      BUTTON_POLL_MS,
      () => {
        const [x, y, modifiers] = global.get_pointer();
        if ((modifiers & BUTTONS_MASK) !== 0 && nowMs() < deadlineMs) {
          return GLib.SOURCE_CONTINUE;
        }
        this.#buttonTimer = 0;
        const frame = this.#window?.get_frame_rect();
        const action = autohideAfterRelease({
          stillElsewhere: this.#window !== null && this.#autohideApplies(),
          pointerOverQuake:
            frame !== undefined &&
            x >= frame.x &&
            x < frame.x + frame.width &&
            y >= frame.y &&
            y < frame.y + frame.height,
        });
        if (action === "hide") {
          this.hide();
        }
        return GLib.SOURCE_REMOVE;
      },
    );
  }

  #cancelAutohide() {
    for (const timer of [this.#autohideTimer, this.#buttonTimer]) {
      if (timer) {
        GLib.Source.remove(timer);
      }
    }
    this.#autohideTimer = 0;
    this.#buttonTimer = 0;
  }

  grabBegan(window) {
    if (window === this.#window) {
      const frame = window.get_frame_rect();
      this.#grabSize = { width: frame.width, height: frame.height };
    }
  }

  /** A resize the user made is reported to the quake, which remembers it for the monitor. */
  grabEnded(window) {
    if (window !== this.#window || this.#grabSize === null) {
      return;
    }
    const before = this.#grabSize;
    this.#grabSize = null;
    const frame = rectOf(window.get_frame_rect());
    if (frame.width === before.width && frame.height === before.height) {
      return;
    }
    const monitor = this.#usable(window.get_monitor());
    if (monitor === null) {
      return;
    }
    const shares = resizeShares({
      frame,
      workArea: rectOf(window.get_work_area_for_monitor(monitor)),
    });
    this.#link.resizedTo({
      connector: this.#monitors.connectorFor(monitor),
      ...shares,
    });
  }

  #linkChanged(names) {
    if (names.includes("Attention")) {
      this.#onAttentionChanged(this);
    }
    for (const [window, { fresh }] of this.#candidates) {
      if (this.#names(window)) {
        this.#adopt(window, { fresh });
        return;
      }
    }
    if (this.#window === null) {
      return;
    }
    if (
      names.includes("Placement") &&
      this.#state === QuakeState.SHOWN &&
      this.#grabSize === null
    ) {
      this.#dockOn(this.#window.get_monitor());
      this.#updateShadow();
    }
    if (names.includes("Pinned")) {
      const label = this.#link.pinned ? "Quake pinned" : "Quake unpinned";
      showOsdOn(
        this.#window.get_monitor(),
        Gio.ThemedIcon.new("view-pin-symbolic"),
        label,
      );
      this.#keepAboveWhilePinned();
      this.focusChanged();
    }
  }

  #keepAboveWhilePinned() {
    if (this.#link.pinned) {
      this.#window.make_above();
    } else {
      this.#window.unmake_above();
    }
  }

  #setState(state) {
    if (this.#state === state) {
      return;
    }
    this.#state = state;
    this.#onStateChanged(this);
  }
}

/**
 * Runs `callback` once `window`'s frame is `rect`, or after a short wait: a client confirms a
 * resize before Mutter moves its frame, and a minimized client may not draw meanwhile.
 */
function whenPlaced(window, rect, callback) {
  const placed = () => {
    const frame = window.get_frame_rect();
    return (
      frame.x === rect.x &&
      frame.y === rect.y &&
      frame.width === rect.width &&
      frame.height === rect.height
    );
  };
  if (placed()) {
    callback();
    return;
  }
  let timer = 0;
  const signals = [];
  const finish = () => {
    for (const signal of signals) {
      window.disconnect(signal);
    }
    signals.length = 0;
    if (timer) {
      GLib.Source.remove(timer);
      timer = 0;
    }
    callback();
  };
  for (const name of ["position-changed", "size-changed"]) {
    signals.push(
      window.connect(name, () => {
        if (placed()) {
          finish();
        }
      }),
    );
  }
  timer = delay(PLACED_WAIT_MS, () => {
    timer = 0;
    finish();
  });
}

/** Mutter 49 dropped the directions argument of `unmaximize`. */
function unmaximize(window) {
  const maximized =
    typeof window.is_maximized === "function"
      ? window.is_maximized()
      : window.get_maximized() !== 0;
  if (!maximized) {
    return;
  }
  if (window.unmaximize.length > 0) {
    window.unmaximize(Meta.MaximizeFlags.BOTH);
  } else {
    window.unmaximize();
  }
}
