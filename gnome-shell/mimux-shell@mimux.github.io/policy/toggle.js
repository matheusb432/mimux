// What the toggle chord and the Shell1 methods do to a quake, by its state.

/** States a quake goes through, as `Shell1.State` reports them. */
export const QuakeState = Object.freeze({
  ABSENT: "absent",
  LAUNCHING: "launching",
  HIDDEN: "hidden",
  SHOWING: "showing",
  SHOWN: "shown",
  HIDING: "hiding",
});

/**
 * The toggle chord: launch a missing quake, show a hidden or hiding one, focus one that shows
 * without focus, and hide a focused one.
 */
export function toggleAction({ state, focused }) {
  switch (state) {
    case QuakeState.ABSENT:
      return "launch";
    case QuakeState.LAUNCHING:
      return "show-when-ready";
    case QuakeState.HIDDEN:
    case QuakeState.HIDING:
      return "show";
    case QuakeState.SHOWING:
    case QuakeState.SHOWN:
      return focused ? "hide" : "focus";
    default:
      return "none";
  }
}

/** `Shell1.Show` and the waiting-agent chord: bring the quake up, never hide it. */
export function showAction({ state, focused }) {
  switch (state) {
    case QuakeState.ABSENT:
      return "launch";
    case QuakeState.LAUNCHING:
      return "show-when-ready";
    case QuakeState.HIDDEN:
    case QuakeState.HIDING:
      return "show";
    case QuakeState.SHOWING:
    case QuakeState.SHOWN:
      return focused ? "none" : "focus";
    default:
      return "none";
  }
}

/** `Shell1.Hide`: slide a showing or shown quake out. */
export function hideAction({ state }) {
  return state === QuakeState.SHOWING || state === QuakeState.SHOWN
    ? "hide"
    : "none";
}
