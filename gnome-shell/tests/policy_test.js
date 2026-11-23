import { expect, test } from "bun:test";

import {
  autohideAfterRelease,
  autohideExpires,
  autohideStarts,
} from "../mimux-shell@mimux.github.io/policy/autohide.js";
import {
  CopySelection,
  copyRequest,
} from "../mimux-shell@mimux.github.io/policy/copy.js";
import {
  failuresAfterExit,
  HEALTHY_RUN_MS,
  RELAUNCH_FAILURES_MAX,
  relaunchDelayMs,
} from "../mimux-shell@mimux.github.io/policy/launch.js";
import {
  chooseMonitor,
  usableMonitor,
  decodePlacement,
  DEFAULT_PLACEMENT,
  dockRect,
  innerSide,
  monitorClip,
  resizeShares,
  sizeFor,
  slideDurationMs,
  slideOffset,
} from "../mimux-shell@mimux.github.io/policy/placement.js";
import {
  applicationObjectPath,
  askApplicationIdBeside,
  defaultQuakeId,
  isAskApplicationId,
  quakePort,
  sessionWindowApplicationIdBeside,
} from "../mimux-shell@mimux.github.io/policy/quake-id.js";
import {
  hideAction,
  QuakeState,
  showAction,
  toggleAction,
} from "../mimux-shell@mimux.github.io/policy/toggle.js";

test("the chord launches, shows, focuses, or hides the focused quake", () => {
  const cases = [
    [QuakeState.ABSENT, false, "launch"],
    [QuakeState.LAUNCHING, false, "show-when-ready"],
    [QuakeState.HIDDEN, false, "show"],
    [QuakeState.HIDING, true, "show"],
    [QuakeState.SHOWN, false, "focus"],
    [QuakeState.SHOWING, false, "focus"],
    [QuakeState.SHOWN, true, "hide"],
    [QuakeState.SHOWING, true, "hide"],
  ];
  for (const [state, focused, expected] of cases) {
    expect(toggleAction({ state, focused })).toBe(expected);
  }
});

test("show never hides and hide only slides a shown quake out", () => {
  expect(showAction({ state: QuakeState.SHOWN, focused: true })).toBe("none");
  expect(showAction({ state: QuakeState.SHOWN, focused: false })).toBe("focus");
  expect(showAction({ state: QuakeState.HIDING, focused: true })).toBe("show");
  expect(showAction({ state: QuakeState.ABSENT, focused: false })).toBe(
    "launch",
  );
  expect(hideAction({ state: QuakeState.SHOWING })).toBe("hide");
  expect(hideAction({ state: QuakeState.HIDDEN })).toBe("none");
  expect(hideAction({ state: QuakeState.LAUNCHING })).toBe("none");
});

test("quake ids name a port, and the default quake prefers the configured port", () => {
  expect(quakePort("io.github.mimux.Gui.Quake.p7681")).toBe(7681);
  for (const other of [
    "io.github.mimux.Gui.p7681",
    "io.github.mimux.Gui.Quake.p0",
    "io.github.mimux.Gui.Quake.p99999",
    "io.github.mimux.Gui.Quake.p7681.extra",
    null,
  ]) {
    expect(quakePort(other)).toBeNull();
  }
  expect(applicationObjectPath("io.github.mimux.Gui.Quake.p7681")).toBe(
    "/io/github/mimux/Gui/Quake/p7681",
  );
  const installedIds = [
    "org.gnome.Nautilus.desktop",
    "io.github.mimux.Gui.Quake.p7700.desktop",
    "io.github.mimux.Gui.Quake.p7681.desktop",
    "io.github.mimux.Gui.p7681.desktop",
  ];
  expect(defaultQuakeId({ configuredPort: 0, installedIds })).toBe(
    "io.github.mimux.Gui.Quake.p7681",
  );
  expect(defaultQuakeId({ configuredPort: 7900, installedIds })).toBe(
    "io.github.mimux.Gui.Quake.p7900",
  );
  expect(defaultQuakeId({ configuredPort: 0, installedIds: [] })).toBeNull();
  expect(askApplicationIdBeside("io.github.mimux.Gui.Quake.p7900")).toBe(
    "io.github.mimux.Gui.Ask.p7900",
  );
  expect(askApplicationIdBeside(null)).toBeNull();
  expect(
    sessionWindowApplicationIdBeside("io.github.mimux.Gui.Quake.p7900"),
  ).toBe("io.github.mimux.Gui.p7900");
  expect(sessionWindowApplicationIdBeside(null)).toBeNull();
});

test("Ask application ids name a port", () => {
  expect(isAskApplicationId("io.github.mimux.Gui.Ask.p7681")).toBe(true);
  for (const other of [
    null,
    "io.github.mimux.Gui.Ask",
    "io.github.mimux.Gui.Ask.p0",
    "io.github.mimux.Gui.Ask.p65536",
    "io.github.mimux.Gui.Ask.p7681.extra",
    "io.github.mimux.Gui.Quake.p7681",
  ]) {
    expect(isAskApplicationId(other)).toBe(false);
  }
});

test("the placement keeps defaults for missing or invalid entries and clamps shares", () => {
  expect(decodePlacement(undefined)).toEqual(DEFAULT_PLACEMENT);
  const placement = decodePlacement({
    edge: "left",
    width: 0.02,
    height: 3,
    monitor: "mouse",
    autohide: "yes",
    "autohide-delay-ms": 400,
    "slide-in-ms": -5,
    "slide-out-ms": 99_999,
    sizes: { "DP-1": [0.5, 0.9], "eDP-1": [0.5], "HDMI-1": "wide" },
    future: true,
  });
  expect(placement.edge).toBe("left");
  expect(placement.width).toBe(0.1);
  expect(placement.height).toBe(1);
  expect(placement.monitor).toBe("primary");
  expect(placement.autohide).toBe(false);
  expect(placement.autohideDelayMs).toBe(400);
  expect(placement.slideInMs).toBe(DEFAULT_PLACEMENT.slideInMs);
  expect(placement.slideOutMs).toBe(2000);
  expect([...placement.sizes.keys()]).toEqual(["DP-1"]);
  expect(sizeFor(placement, "DP-1")).toEqual({ width: 0.5, height: 0.9 });
  expect(sizeFor(placement, "eDP-1")).toEqual({ width: 0.1, height: 1 });
});

test("monitor policies fall back to the primary, or to none, for monitors Mutter does not have", () => {
  const monitors = { count: 2, primary: 0, pointer: 1, focused: 1 };
  for (const policy of ["primary", "pointer", "focus"]) {
    expect(
      chooseMonitor({ policy, ...monitors, pointer: -1, focused: -1 }),
    ).toBe(0);
    expect(chooseMonitor({ policy, ...monitors, pointer: 5, focused: 5 })).toBe(
      0,
    );
    expect(chooseMonitor({ policy, ...monitors, count: 0 })).toBe(null);
  }
  expect(chooseMonitor({ policy: "primary", ...monitors, primary: -1 })).toBe(
    null,
  );
  expect(chooseMonitor({ policy: "pointer", ...monitors, primary: -1 })).toBe(
    1,
  );
  expect(chooseMonitor({ policy: "focus", ...monitors, focused: -1 })).toBe(1);
  expect(usableMonitor(3, { count: 2, primary: 1 })).toBe(1);
  expect(usableMonitor(1.5, { count: 2, primary: 0 })).toBe(0);
});

test("monitor policies pick the primary, the pointer's, or the focused window's monitor", () => {
  const monitors = { count: 3, primary: 0, pointer: 1, focused: 2 };
  expect(chooseMonitor({ policy: "primary", ...monitors })).toBe(0);
  expect(chooseMonitor({ policy: "pointer", ...monitors })).toBe(1);
  expect(chooseMonitor({ policy: "focus", ...monitors })).toBe(2);
  expect(chooseMonitor({ policy: "focus", ...monitors, focused: null })).toBe(
    1,
  );
});

test("the dock sits flush with its edge, centered along it, and slides from past the monitor", () => {
  const workArea = { x: 100, y: 32, width: 1000, height: 600 };
  const monitor = { x: 100, y: 0, width: 1000, height: 632 };
  const right = dockRect({
    workArea,
    edge: "right",
    size: { width: 0.4, height: 0.5 },
  });
  expect(right).toEqual({ x: 700, y: 182, width: 400, height: 300 });
  expect(
    slideOffset({ edge: "right", rect: right, monitor, marginPx: 24 }),
  ).toEqual({
    x: 424,
    y: 0,
  });
  const top = dockRect({
    workArea,
    edge: "top",
    size: { width: 1, height: 0.4 },
  });
  expect(top).toEqual({ x: 100, y: 32, width: 1000, height: 240 });
  expect(slideOffset({ edge: "top", rect: top, monitor, marginPx: 0 })).toEqual(
    {
      x: 0,
      y: -272,
    },
  );
  const left = dockRect({
    workArea,
    edge: "left",
    size: { width: 0.25, height: 1 },
  });
  expect(left).toEqual({ x: 100, y: 32, width: 250, height: 600 });
  expect(
    slideOffset({ edge: "left", rect: left, monitor, marginPx: 10 }).x,
  ).toBe(-260);
  const bottom = dockRect({
    workArea,
    edge: "bottom",
    size: { width: 1, height: 0.5 },
  });
  expect(bottom.y + bottom.height).toBe(workArea.y + workArea.height);
  expect(
    slideOffset({ edge: "bottom", rect: bottom, monitor, marginPx: 0 }).y,
  ).toBe(monitor.y + monitor.height - bottom.y);
  expect(innerSide("right")).toBe("left");
  expect(innerSide("top")).toBe("bottom");
});

test("the slide is clipped to its monitor and skipped when animations are off", () => {
  expect(
    monitorClip({
      monitor: { x: 0, y: 0, width: 1920, height: 1080 },
      actor: { x: 1152, y: 0 },
      translation: { x: 300, y: 0 },
    }),
  ).toEqual({ x: -1452, y: 0, width: 1920, height: 1080 });
  expect(slideDurationMs(180, true)).toBe(180);
  expect(slideDurationMs(180, false)).toBe(0);
});

test("a resize reports its shares of the work area, held within bounds", () => {
  const workArea = { x: 0, y: 0, width: 2000, height: 1000 };
  expect(
    resizeShares({ frame: { width: 900, height: 1000 }, workArea }),
  ).toEqual({
    width: 0.45,
    height: 1,
  });
  expect(
    resizeShares({ frame: { width: 20, height: 1200 }, workArea }),
  ).toEqual({
    width: 0.1,
    height: 1,
  });
});

const quakeMonitor = 0;
const elsewhere = {
  isQuake: false,
  sameProcess: false,
  transientForQuake: false,
  monitor: 0,
  windowClass: "org.gnome.Nautilus",
  title: "Files",
  size: { width: 800, height: 600 },
};

test("autohide waits only when focus moves to another window on the quake's monitor", () => {
  const base = { autohide: true, pinned: false, shown: true, quakeMonitor };
  expect(autohideStarts({ ...base, focus: elsewhere })).toBe(true);
  expect(autohideStarts({ ...base, autohide: false, focus: elsewhere })).toBe(
    false,
  );
  expect(autohideStarts({ ...base, pinned: true, focus: elsewhere })).toBe(
    false,
  );
  expect(autohideStarts({ ...base, shown: false, focus: elsewhere })).toBe(
    false,
  );
  expect(autohideStarts({ ...base, focus: null })).toBe(false);
  for (const exempt of [
    { isQuake: true },
    { sameProcess: true },
    { transientForQuake: true },
    { monitor: 1 },
    { windowClass: "wl-clipboard" },
    { title: "wl-copy" },
    { size: { width: 1, height: 1 } },
    { windowClass: "ClawdDesk" },
  ]) {
    expect(
      autohideStarts({ ...base, focus: { ...elsewhere, ...exempt } }),
    ).toBe(false);
  }
});

test("autohide hides after the wait unless focus came back or a drag may drop on the quake", () => {
  expect(autohideExpires({ stillElsewhere: true, buttonHeld: false })).toBe(
    "hide",
  );
  expect(autohideExpires({ stillElsewhere: false, buttonHeld: false })).toBe(
    "none",
  );
  expect(autohideExpires({ stillElsewhere: true, buttonHeld: true })).toBe(
    "wait-for-release",
  );
  expect(
    autohideAfterRelease({ stillElsewhere: true, pointerOverQuake: true }),
  ).toBe("none");
  expect(
    autohideAfterRelease({ stillElsewhere: true, pointerOverQuake: false }),
  ).toBe("hide");
});

test("relaunches back off, stop after too many failures, and a healthy run forgets them", () => {
  expect(relaunchDelayMs(0)).toBe(2000);
  expect(relaunchDelayMs(1)).toBe(5000);
  expect(relaunchDelayMs(9)).toBe(60_000);
  expect(relaunchDelayMs(RELAUNCH_FAILURES_MAX)).toBeNull();
  expect(failuresAfterExit({ failures: 4, ranMs: HEALTHY_RUN_MS })).toBe(0);
  expect(failuresAfterExit({ failures: 4, ranMs: 500 })).toBe(5);
  expect(failuresAfterExit({ failures: 0, ranMs: null })).toBe(1);
});

test("a copy replaces the clipboard unless it names the primary selection", () => {
  expect(copyRequest({ text: "copied", selection: null })).toEqual({
    text: "copied",
    selection: CopySelection.CLIPBOARD,
  });
  expect(copyRequest({ text: "", selection: "primary" })).toEqual({
    text: "",
    selection: CopySelection.PRIMARY,
  });
});

test("a copy without text or naming another selection is refused", () => {
  expect(() => copyRequest({ text: null, selection: "clipboard" })).toThrow(
    "Copy needs a text option",
  );
  expect(() => copyRequest({ text: "copied", selection: "secondary" })).toThrow(
    "secondary names no selection",
  );
});
