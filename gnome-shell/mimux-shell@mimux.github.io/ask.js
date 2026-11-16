// Keeps each Ask window out of the dash, the overview, and Alt+Tab while it is minimized, so its
// warm process takes no place there, and lists it again while it shows, which lets the window
// minimize itself when its close button asks to.
//
// Shows an Ask window when it asks through `Shell1.Show`: a summon from a keybinding carries no
// activation token, so Mutter would only mark the window as demanding attention, and GNOME Shell
// shows no notification for a window kept out of the window lists.

import * as Main from "resource:///org/gnome/shell/ui/main.js";

import { hideFromWindowLists, showInWindowLists } from "./window-lists.js";

export class AskWindows {
  /** Each adopted window's application id and signal handlers. */
  #windows = new Map();

  adopt(window, applicationId) {
    if (this.#windows.has(window)) {
      return;
    }
    const sync = () => {
      if (window.minimized) {
        hideFromWindowLists(window);
      } else {
        showInWindowLists(window);
      }
    };
    this.#windows.set(window, {
      applicationId,
      signals: [
        window.connect("notify::minimized", sync),
        window.connect("unmanaged", () => this.#forget(window)),
      ],
    });
    sync();
  }

  /** Raises and focuses the Ask window of `applicationId`. */
  show(applicationId) {
    for (const [window, adopted] of this.#windows) {
      if (adopted.applicationId === applicationId) {
        Main.activateWindow(window, global.get_current_time());
        return;
      }
    }
    throw new Error(`${applicationId} has no Ask window`);
  }

  destroy() {
    for (const window of this.#windows.keys()) {
      this.#forget(window);
      showInWindowLists(window);
    }
  }

  #forget(window) {
    for (const signal of this.#windows.get(window).signals) {
      window.disconnect(signal);
    }
    this.#windows.delete(window);
  }
}
