// When the extension starts the quake again after it exited or never came up. It never kills a
// slow start; it only waits, and backs off while starts keep failing.

const RELAUNCH_DELAYS_MS = [2_000, 5_000, 15_000, 30_000, 60_000];
/** Failed starts in a row after which the quake waits for the next summon. */
export const RELAUNCH_FAILURES_MAX = 20;
/** A quake that ran this long started fine, which forgets earlier failures. */
export const HEALTHY_RUN_MS = 60_000;
/** How long a start may take to show the quake's window before it counts as failed. */
export const LAUNCH_WAIT_MS = 120_000;

/** The wait before the next start after `failures` failed in a row, or null to stop. */
export function relaunchDelayMs(failures) {
  if (failures >= RELAUNCH_FAILURES_MAX) {
    return null;
  }
  return RELAUNCH_DELAYS_MS[Math.min(failures, RELAUNCH_DELAYS_MS.length - 1)];
}

/** The failures in a row once a quake that ran for `ranMs` exited. */
export function failuresAfterExit({ failures, ranMs }) {
  return ranMs !== null && ranMs >= HEALTHY_RUN_MS ? 0 : failures + 1;
}
