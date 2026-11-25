# Panels and motion

## Panels

Menus, lists, and details open as panels inside their window, on one overlay layer over the whole window, rather than as separate popup surfaces: the profile selector, a tab's and an Agents row's menus, a question's options, the usage details, an agent's task, the [Appearance panel's](configuration.md#appearance-panel) Animation and Shader rate choices, the [catalog editor's](catalog-editor.md#catalog-editor) choices, and the menu of text.
A panel takes no grab, so screenshots and the rest of the window keep working while it shows; one panel shows at a time, and opening another closes it.
A choice list opens below its button, marks the chosen choice and starts the keyboard there, and closes once a choice is made.
Right-clicking a text field or selectable text while no panel shows, or pressing the Menu key or Shift+F10 there, opens its menu with Cut, Copy, Paste, Delete, and Select all, or Copy and Select all for text that cannot be edited, in place of GTK's own menu; within a panel or the paste confirmation's preview it opens none, and Ctrl+C copies a selection.
Ctrl+. and Ctrl+; open no emoji chooser.

A press outside the panel closes it and still reaches what it pressed, so clicking another tab closes a menu and selects that tab; a press on the terminal or on the button that opened the panel only closes it, as does a right-click outside the panel.
Esc closes it too, as does moving the keyboard elsewhere, such as to the session palette.
While a panel shows it holds the keyboard and the terminal takes no input: Up and Down, or Tab and Shift+Tab, move between its items, wrapping around, Home and End reach the first and last, Enter runs an item, and the window's keybindings wait until it closes.
Hovering an item moves the keyboard there too, and closing the panel returns the keyboard to where it was.
Headers, details, usage figures, and task text can be selected and copied; items are buttons.

A panel opens beside what opened it, toward the terminal: below a tab or the profile button, above a quake tab, at the pointer for an Agents row's menu, and beside the sidebar for its options, usage, and tasks.
Near the window's edges it opens on the side with more room and shifts to stay inside the window, and taller than its room, as in a short quake window, its body scrolls under its header.
Panels draw the smoked glass the Agents sidebar uses, lit as [the glass light](#glass-light) says, with text in the tab row's sizes; Kill asking to confirm glows coral.
A panel that lies over the terminal alone, while the terminal runs [custom shaders](configuration.md#custom-shaders), blurs the picture beneath it so widely that no text there reads, and turns its violet to a tint over the blur; elsewhere, such as over the sidebar or the tab row, or while the terminal runs no custom shader, the panel is opaque.
[The overlay layer](../../crates/mimux-gui/src/overlay_layer.rs) owns these rules, with [placement](../../crates/mimux-gui/src/overlay_layer/placement.rs), [pointer routing](../../crates/mimux-gui/src/overlay_layer/pointer_gate.rs), [item keys](../../crates/mimux-gui/src/overlay_layer/item_keys.rs), [the text menu](../../crates/mimux-gui/src/overlay_layer/text_menu.rs), and [choice lists](../../crates/mimux-gui/src/choice_button.rs).

## Glass light

The glass family, the session window's top bar, the Agents sidebar, the panels, the session palette, the task picker, and the catalog editor, catches light: a bright hairline along its top edge, a sheen fading down from it, and a lit edge where it meets the terminal, the top bar's bottom edge and the sidebar's edge toward the terminal, while a panel's and a card's border takes the edge's light.
A faint, still frost grain lies inside the glass, over its tint and under its content, so the glass reads as a material over dark or flat pictures.
Light and grain keep the glass's smoked darkness and show the same whether or not the terminal runs custom shaders.
The header's window controls and its own buttons, the Agents, profile selector, new tab, command palette, and Branches buttons, are flat icons on the glass: a soft fill with the tabs' rounded corners shows under the pointer, deepens while pressed and while the Agents sidebar or the Branches panel is open, and turns coral on close.
The Ask window's window controls look the same, and the GTK theme leaves these buttons' look alone.
[The glass light](../../crates/mimux-gui/src/glass_light.rs) owns the tuning and [its grain](../../crates/mimux-gui/src/glass_light/grain.rs), [the glass rules' lit parts](../../crates/mimux-gui/src/glass_light/glass.css) draw the glass with it, unlit in [the window's stylesheet](../../crates/mimux-gui/src/style.css) and lit in the light's own, and [the header buttons' rules](../../crates/mimux-gui/src/glass_light.css) draw the buttons.

## Motion

The session palette, the [task picker](task-picker.md#task-picker), the quake's session list, the [panels](#panels), and the cards over the terminal, such as a tab's stopped or disconnected card, the drop card, the lost-server panel, the upload status, the notices of the palette, the task picker, and the quake's session list, and the palette's kill confirmation, fade in while rising into place and fade out while sinking back, closing quicker than they open; the scrim behind a card fades with it.
A kill confirmation fades out over the row that returns in its place.
A side panel opening the empty slot slides in from the right while it fades in, and the last one closing slides back out before the terminal takes its room back, so the terminal and its session's window resize once each way; a panel replacing another crossfades with it.
The Agents sidebar slides in from the left the same way while its glass fades in with it, and the terminal's text makes room as it starts to open and takes the room back once it has closed.
The keyboard moves as soon as a surface opens or starts to close, a closing surface takes no clicks, and reopening one while it closes turns it back.
GNOME's reduce animations setting, which GTK reads as `gtk-enable-animations`, shows and hides every surface at once.
[Motion](../../crates/mimux-gui/src/motion.rs) owns the timings and moves each surface on its window's frame clock.

Tabs grow into the tab row and shrink out of it over the same timings: a new tab widens from nothing while its neighbors make room and its content fades in once it has some, and a closing tab gives up its clicks, hover, and selected look at once, then fades and narrows away while its neighbors close the gap; a project's underline stretches and shrinks with its tabs.
A tab reopened while it closes, as a stopped session or the Settings tab reopens in a new tab, turns back in place.
Tabs that come or go together, such as a window's restored tabs or a profile switch, and a window's first tabs show at once, as everything does under reduce animations, and the row scrolls along to a newly shown tab while it grows.
[Tab motion](../../crates/mimux-gui/src/tab_row/tab_motion.rs) decides where each tab stands and [the strip layout](../../crates/mimux-gui/src/tab_row/strip_layout.rs) where it goes.
