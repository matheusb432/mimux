# Panels and motion

## Panels

Menus, lists, and details use a single overlay inside the window. This includes the profile selector, tab and Agents row menus, question options, usage details, agent tasks, text menus, the [Appearance panel's](configuration.md#appearance-panel) Animation and Shader rate choices, and the [catalog editor's](catalog-editor.md#catalog-editor) choices.
A panel takes no grab, so screenshots and the rest of the window keep working while it shows; one panel shows at a time, and opening another closes it.
A choice list opens below its button and focuses the current choice. Selecting an item closes the list.
With no panel open, right-click a text field or selectable text, or press Menu or Shift+F10 there, to open Mimux's text menu in place of GTK's. Editable fields offer Cut, Copy, Paste, Delete, and Select all. Read-only text offers Copy and Select all. The menu stays closed inside panels and the paste preview, where Ctrl+C can still copy a selection.
Ctrl+. and Ctrl+; open no emoji chooser.

Clicking outside the panel closes it and usually passes the click through. For example, clicking another tab closes the panel and switches tabs. Clicks on the terminal or the button that opened the panel, and right-clicks outside it, just dismiss the panel.
Esc closes it too, as does moving the keyboard elsewhere, such as to the session palette.
While a panel shows it holds the keyboard and the terminal takes no input: Up and Down, or Tab and Shift+Tab, move between its items, wrapping around, Home and End reach the first and last, Enter runs an item, and the window's keybindings wait until it closes.
Hovering over an item focuses it. Closing the panel returns focus to the previous control.
Headers, details, usage figures, and task text can be selected and copied; items are buttons.

A panel opens beside what opened it, toward the terminal: below a tab or the profile button, above a quake tab, at the pointer for an Agents row's menu, and beside the sidebar for its options, usage, and tasks.
Near a window edge, the panel opens on the side with more room and shifts to stay inside the window. If the panel is too tall, its body scrolls beneath the header.
Panels draw the smoked glass the Agents sidebar uses, lit as [the glass light](#glass-light) says, with text in the tab row's sizes; Kill asking to confirm glows coral.
A panel that lies over the terminal alone, while the terminal runs [custom shaders](configuration.md#custom-shaders), blurs the picture beneath it so widely that no text there reads, and turns its violet to a tint over the blur; elsewhere, such as over the sidebar or the tab row, or while the terminal runs no custom shader, the panel is opaque.
The [overlay layer](../../crates/mimux-gui/src/overlay_layer.rs) lays out panels using the [placement code](../../crates/mimux-gui/src/overlay_layer/placement.rs) and routes mouse and keyboard input through [pointer handling](../../crates/mimux-gui/src/overlay_layer/pointer_gate.rs) and [item shortcuts](../../crates/mimux-gui/src/overlay_layer/item_keys.rs). It also provides the [text menu](../../crates/mimux-gui/src/overlay_layer/text_menu.rs). The [choice list widget](../../crates/mimux-gui/src/choice_button.rs) opens its options in the overlay.

## Glass light

The top bar, Agents sidebar, panels, session palette, task picker, and catalog editor have a thin highlight along the top and a sheen that fades downward. The top bar and sidebar also have a highlight along the edge facing the terminal. On panels and cards, the highlight follows the border.
A faint, stationary grain sits over the tint and behind the content. It stays visible over dark or flat backgrounds.
Light and grain keep the glass's smoked darkness and show the same whether or not the terminal runs custom shaders.
The header's window controls and its own buttons, the Agents, profile selector, new tab, command palette, and Branches buttons, are flat icons on the glass: a soft fill with the tabs' rounded corners shows under the pointer, deepens while pressed and while the Agents sidebar or the Branches panel is open, and turns coral on close.
The Ask window's window controls look the same, and the GTK theme leaves these buttons' look alone.
The [glass lighting code](../../crates/mimux-gui/src/glass_light.rs) sets the lighting parameters and generates [the grain texture](../../crates/mimux-gui/src/glass_light/grain.rs). The [window stylesheet](../../crates/mimux-gui/src/style.css) supplies the unlit styles, the [glass stylesheet](../../crates/mimux-gui/src/glass_light/glass.css) applies the lighting, and the [header button stylesheet](../../crates/mimux-gui/src/glass_light.css) styles the controls.

## Motion

The session palette, [task picker](task-picker.md#task-picker), quake session list, [panels](#panels), and cards over the terminal rise and fade in, then sink and fade out more quickly. This includes stopped and disconnected tab cards, the drop card, the lost-server panel, upload status, palette, picker and session-list notices, and the palette's kill confirmation. The dimming behind a card fades with it.
A kill confirmation fades out over the row that returns in its place.
A side panel slides in from the right and fades in. The last panel to close slides out before the terminal expands again. This resizes the terminal and its session window once on open and once on close. When one panel replaces another, they crossfade.
The Agents sidebar slides in from the left the same way while its glass fades in with it, and the terminal's text makes room as it starts to open and takes the room back once it has closed.
Keyboard focus changes as soon as an overlay opens or starts closing. A closing overlay ignores clicks. Reopening it reverses the animation.
GNOME's reduce animations setting, which GTK reads as `gtk-enable-animations`, shows and hides every surface at once.
The [animation code](../../crates/mimux-gui/src/motion.rs) sets the durations and updates each surface on its window's frame clock.

A new tab grows from zero width as its neighbors make room, then its contents fade in. A closing tab immediately stops responding to clicks and hover and loses its selected styling. It then fades and narrows as its neighbors close the gap. The project underline stretches or shrinks with the tabs on the same timing.
Reopening a tab during its close animation reverses the animation in place. This applies when reopening a stopped session or the Settings tab in a new tab.
Tabs that come or go together, such as a window's restored tabs or a profile switch, and a window's first tabs show at once, as everything does under reduce animations, and the row scrolls along to a newly shown tab while it grows.
The [tab animation code](../../crates/mimux-gui/src/tab_row/tab_motion.rs) interpolates positions between updates to the [tab strip layout](../../crates/mimux-gui/src/tab_row/strip_layout.rs).
