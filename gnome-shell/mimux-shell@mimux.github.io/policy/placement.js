// Where the quake docks, from the Placement the quake reports: its monitor, its rectangle in that
// monitor's work area, where its slide starts, and the shares a user resize reports back.

const EDGES = new Set(["top", "right", "bottom", "left"]);
const MONITOR_POLICIES = new Set(["primary", "pointer", "focus"]);
const SHARE_MIN = 0.1;
const SHARE_MAX = 1;
const DURATION_MS_MAX = 2000;

/** The placement while the quake reports none: the quake's own defaults. */
export const DEFAULT_PLACEMENT = Object.freeze({
  edge: "right",
  width: 0.4,
  height: 1,
  monitor: "primary",
  autohide: false,
  autohideDelayMs: 300,
  slideInMs: 180,
  slideOutMs: 130,
  sizes: new Map(),
});

function share(value, fallback) {
  return typeof value === "number" && Number.isFinite(value)
    ? Math.min(Math.max(value, SHARE_MIN), SHARE_MAX)
    : fallback;
}

function duration(value, fallback) {
  return Number.isInteger(value) && value >= 0
    ? Math.min(value, DURATION_MS_MAX)
    : fallback;
}

/**
 * The placement in a `Placement` dictionary whose values are already unpacked; a missing or
 * invalid entry keeps its default, and unknown entries are ignored.
 */
export function decodePlacement(dict) {
  const entries = dict ?? {};
  const fallback = DEFAULT_PLACEMENT;
  const sizes = new Map();
  for (const [connector, size] of Object.entries(entries.sizes ?? {})) {
    if (Array.isArray(size) && size.length === 2) {
      sizes.set(connector, {
        width: share(size[0], fallback.width),
        height: share(size[1], fallback.height),
      });
    }
  }
  return {
    edge: EDGES.has(entries.edge) ? entries.edge : fallback.edge,
    width: share(entries.width, fallback.width),
    height: share(entries.height, fallback.height),
    monitor: MONITOR_POLICIES.has(entries.monitor)
      ? entries.monitor
      : fallback.monitor,
    autohide:
      typeof entries.autohide === "boolean"
        ? entries.autohide
        : fallback.autohide,
    autohideDelayMs: duration(
      entries["autohide-delay-ms"],
      fallback.autohideDelayMs,
    ),
    slideInMs: duration(entries["slide-in-ms"], fallback.slideInMs),
    slideOutMs: duration(entries["slide-out-ms"], fallback.slideOutMs),
    sizes,
  };
}

/** The shares of the work area the quake takes on the monitor with `connector`. */
export function sizeFor(placement, connector) {
  return (
    placement.sizes.get(connector) ?? {
      width: placement.width,
      height: placement.height,
    }
  );
}

/** The monitor index a hidden quake shows on. */
export function chooseMonitor({ policy, count, primary, pointer, focused }) {
  const existing = (index) => existingMonitor(index, count);
  switch (policy) {
    case "pointer":
      return usableMonitor(pointer, { count, primary });
    case "focus":
      return usableMonitor(existing(focused) ?? pointer, { count, primary });
    default:
      return usableMonitor(primary, { count, primary });
  }
}

/** `index` when it names one of Mutter's `count` monitors, else null. */
export function existingMonitor(index, count) {
  return Number.isInteger(index) && index >= 0 && index < count ? index : null;
}

/**
 * `index` when it names one of the `count` monitors, else the primary when that does, else null,
 * as while every monitor sleeps. Mutter aborts GNOME Shell when asked for the work area of a
 * monitor it does not have, rather than throwing.
 */
export function usableMonitor(index, { count, primary }) {
  return existingMonitor(index, count) ?? existingMonitor(primary, count);
}

/** The quake's frame in `workArea`, flush with `edge` and centered along it. */
export function dockRect({ workArea, edge, size }) {
  const width = Math.max(1, Math.round(workArea.width * size.width));
  const height = Math.max(1, Math.round(workArea.height * size.height));
  const centeredX = workArea.x + Math.round((workArea.width - width) / 2);
  const centeredY = workArea.y + Math.round((workArea.height - height) / 2);
  switch (edge) {
    case "top":
      return { x: centeredX, y: workArea.y, width, height };
    case "bottom":
      return {
        x: centeredX,
        y: workArea.y + workArea.height - height,
        width,
        height,
      };
    case "left":
      return { x: workArea.x, y: centeredY, width, height };
    default:
      return {
        x: workArea.x + workArea.width - width,
        y: centeredY,
        width,
        height,
      };
  }
}

/**
 * The translation that puts `rect`, and a shadow `marginPx` wide beside it, just past `monitor`'s
 * `edge`, where the slide in starts and the slide out ends.
 */
export function slideOffset({ edge, rect, monitor, marginPx }) {
  switch (edge) {
    case "top":
      return { x: 0, y: monitor.y - (rect.y + rect.height) - marginPx };
    case "bottom":
      return { x: 0, y: monitor.y + monitor.height - rect.y + marginPx };
    case "left":
      return { x: monitor.x - (rect.x + rect.width) - marginPx, y: 0 };
    default:
      return { x: monitor.x + monitor.width - rect.x + marginPx, y: 0 };
  }
}

/** The part of `monitor` in the coordinates of an actor at `actor`, translated by `translation`. */
export function monitorClip({ monitor, actor, translation }) {
  return {
    x: monitor.x - actor.x - translation.x,
    y: monitor.y - actor.y - translation.y,
    width: monitor.width,
    height: monitor.height,
  };
}

/** The shares of `workArea` a resized `frame` takes, as `ResizedTo` reports them. */
export function resizeShares({ frame, workArea }) {
  return {
    width: share(frame.width / workArea.width, SHARE_MAX),
    height: share(frame.height / workArea.height, SHARE_MAX),
  };
}

/** A slide's length: none when GNOME's animations are off. */
export function slideDurationMs(baseMs, enableAnimations) {
  return enableAnimations ? baseMs : 0;
}

/** The side of the frame facing the screen's middle, where the shadow falls. */
export function innerSide(edge) {
  return { top: "bottom", right: "left", bottom: "top", left: "right" }[edge];
}
