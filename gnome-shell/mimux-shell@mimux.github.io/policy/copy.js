// What `Shell1.Copy` writes. Mutter takes a Wayland client's own write only while the client has
// keyboard focus and input newer than the current selection's, so mimux-gui copies through GNOME
// Shell, which neither rule limits.

export const CopySelection = Object.freeze({
  CLIPBOARD: "clipboard",
  PRIMARY: "primary",
});

/**
 * The text and the selection a copy replaces, from its `text` and `selection` options; the
 * selection defaults to the clipboard. Throws for a missing text or an unknown selection, which
 * `Shell1.Copy` returns as an error, so the caller writes through its toolkit instead.
 */
export function copyRequest({ text, selection }) {
  if (typeof text !== "string") {
    throw new Error("Copy needs a text option");
  }
  const target = selection ?? CopySelection.CLIPBOARD;
  if (!Object.values(CopySelection).includes(target)) {
    throw new Error(`${target} names no selection`);
  }
  return { text, selection: target };
}
