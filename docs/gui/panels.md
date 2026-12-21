# Panels and motion

Menus, option lists, usage details, and the side panels share the same behavior, so this page describes it once.

## Panels

Menus and lists open inside the window, one at a time.

| Key | Does |
| -- | -- |
| Up, Down, Tab, Shift+Tab | Moves between items |
| Home, End | First and last item |
| Enter | Runs the item |
| Esc | Closes the panel |

Clicking outside also closes it. That click still does what it would have done, such as switching tabs, except on the terminal or the button that opened the panel. A right-click outside only closes it.
While a panel is open, the terminal receives no typing and window keybindings wait. Closing it returns the keyboard to where it was.
Text in panels, such as usage figures, can be selected and copied with Ctrl+C.

Right-click a text field or selectable text, or press Menu or Shift+F10 there, for Cut, Copy, Paste, Delete, and Select all.

## Side panels

The [Agents sidebar](agents.md) opens on the left. [Branches](branches.md) and [Appearance](configuration.md#appearance-panel) share the right side, so opening one replaces the other. The terminal narrows while a side panel is open and gets its width back afterwards.

## Glass light

Menus, the sidebar, the top bar, and cards are dark translucent glass with a thin highlight along the top. When the terminal runs a [custom shader](configuration.md#custom-shaders), the glass blurs the picture behind it so text on top stays readable. Elsewhere, menus and cards are opaque.

## Motion

Panels, cards, and tabs fade or slide as they open and close. Keyboard focus moves at once, without waiting for the animation, and reopening something while it closes reverses it.
To turn animations off, use GNOME's **Reduce animation** accessibility setting, or `gtk-enable-animations=false` in GTK's settings on other desktops.
