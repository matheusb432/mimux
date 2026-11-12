// When autohide hides the quake: only after focus stayed for a moment on another window on the
// quake's monitor that is not the quake's own, a clipboard helper, or Clawd, and not mid-drag.

const CLIPBOARD_HELPER = /^wl-(clipboard|copy|paste)$/;
/** Clawd's desk windows share this X11 class. */
const PET_WINDOW_CLASS = "ClawdDesk";

/**
 * Whether focus moving to `focus` starts the autohide wait. `focus` is null when no window has
 * focus, as while a shell menu or banner takes it, which never hides the quake; otherwise it
 * names what the window is relative to the quake.
 */
export function autohideStarts({
  autohide,
  pinned,
  shown,
  quakeMonitor,
  focus,
}) {
  if (!autohide || pinned || !shown || focus === null) {
    return false;
  }
  if (focus.isQuake || focus.sameProcess || focus.transientForQuake) {
    return false;
  }
  if (focus.monitor !== quakeMonitor) {
    return false;
  }
  if (
    focus.size !== undefined &&
    focus.size.width <= 1 &&
    focus.size.height <= 1
  ) {
    return false;
  }
  return !isClipboardHelper(focus) && focus.windowClass !== PET_WINDOW_CLASS;
}

function isClipboardHelper({ windowClass, title }) {
  return (
    CLIPBOARD_HELPER.test(windowClass ?? "") ||
    CLIPBOARD_HELPER.test(title ?? "")
  );
}

/**
 * What the end of the wait does: hide when focus is still elsewhere, and wait for the pointer
 * button's release while a drag may be dropping onto the quake.
 */
export function autohideExpires({ stillElsewhere, buttonHeld }) {
  if (!stillElsewhere) {
    return "none";
  }
  return buttonHeld ? "wait-for-release" : "hide";
}

/** After a held button's release: hide unless the drop landed on the quake. */
export function autohideAfterRelease({ stillElsewhere, pointerOverQuake }) {
  return stillElsewhere && !pointerOverQuake ? "hide" : "none";
}
