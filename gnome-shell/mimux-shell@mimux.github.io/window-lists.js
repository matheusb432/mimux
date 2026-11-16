// Takes a window out of the dash, the overview, and Alt+Tab, and puts it back. Mutter 49 and later
// refuse to minimize a window they keep out of those lists, so minimize such a window through
// `minimizeUnlisted`.

export function hideFromWindowLists(window) {
  if (typeof window.hide_from_window_list === "function") {
    window.hide_from_window_list();
    return;
  }
  // Mutter before 49 has no such call, and GNOME Shell 46 to 48 read `skip_taskbar` in JavaScript,
  // so an own property hides the window from their lists.
  Object.defineProperty(window, "skip_taskbar", {
    get: () => true,
    configurable: true,
  });
}

export function showInWindowLists(window) {
  if (typeof window.show_in_window_list === "function") {
    window.show_in_window_list();
    return;
  }
  delete window.skip_taskbar;
}

/** Minimizes `window`, which stays out of the window lists. */
export function minimizeUnlisted(window) {
  if (typeof window.show_in_window_list === "function") {
    window.show_in_window_list();
    window.minimize();
    window.hide_from_window_list();
    return;
  }
  window.minimize();
}
