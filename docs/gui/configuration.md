# Configuration

The window reads the ordinary Ghostty configuration when it starts, so system Ghostty windows and mimux-gui share one set of files.
It loads `config` and then `config.ghostty` from `$XDG_CONFIG_HOME/ghostty`, their `config-file` includes, and the selected theme from that directory's `themes` or the `themes` of the Ghostty installation on `PATH` (or `GHOSTTY_RESOURCES_DIR`), or from the file a theme names by an absolute or `~/` path.
The window always uses a dark style, so a `light:…,dark:…` theme uses its dark theme.
[The configuration models](../../crates/mimux-models/src/ghostty/config.rs) list the supported keys.
The log warns, with file and line, about keys Ghostty 1.4.0 does not know, invalid values, and unreadable files, and names on one line the Ghostty settings the window does not apply, so a full Ghostty configuration does not bury real problems.

The window reloads the configuration once its files stop changing for a moment, at once when the appearance editor replaces the window's own [appearance file](#saved-appearance), and on the `reload_config` keybinding.
It watches every file it read or looked for, including missing default files, optional includes, theme files, and custom shaders, so creating or editing any of them reloads.
A reload applies fonts, colors, the palette, padding, the cursor, background opacity, custom shaders, keybindings, input settings, `tab-inherit-working-directory`, the image storage limit, and the Kitty clipboard write limit to every tab and to tabs opened later, as Ghostty's reload does: programs keep colors they set themselves, a font size a keybinding chose stays, and a key sequence or key table in progress ends.
A reload whose font does not load keeps the previous configuration.
The [configuration watcher](../../crates/mimux-gui/src/config_reload.rs) monitors the files. The [reload schedule](../../crates/mimux-gui/src/config_reload/reload_schedule.rs) determines when to reload and whether to apply the result.

Fonts and padding scale as in Ghostty 1.4.0's GTK window: the monitor's scale times the desktop's text scaling sets the resolution, so each surface measures its font at its own scale.
Under fractional scaling, such as 125% or 150%, that scale is the monitor's own, and the terminal draws one pixel of its picture to each of the monitor's, as Ghostty 1.4.0 does, so text stays as sharp as at 100% or 200%.
Moving the window to a differently scaled monitor redraws it at that monitor's scale.
As in Ghostty, [the surface layout](../../crates/mimux-gui/src/surface_layout.rs) puts leftover height below the grid unless `window-padding-balance` centers it. The first row starts at the top padding, just below the tab row or Ask header bar. The last row ends less than a row short of the bottom edge or the quake's tab row. A bar extended to the window edge by `window-padding-color`, such as a tmux status line, stays one row tall only at the top.
Without `font-family`, an installed JetBrains Mono, the face Ghostty builds in, renders text, and fontconfig's monospace family stands in when it is missing.
As in Ghostty, `font-style` and its `-bold`, `-italic`, and `-bold-italic` forms pick a named style of the configured families, or with `false` draw that style in the regular faces, and `freetype-load-flags` sets FreeType's hinting.
Nerd Font icons and emoji come from the Symbols Nerd Font, Noto Color Emoji, and Noto Emoji fonts built into the window, as in Ghostty, so they need no installed fonts; [their provenance](../../crates/mimux-terminal-renderer/fonts/PROVENANCE) records sources and licenses.
Box-drawing, block, braille, Powerline, and legacy computing characters, underlines, and cursors are drawn to fit the cell rather than taken from a font, as Ghostty draws them.
As in Ghostty 1.4.0, the `adjust-*` settings change font cell measurements by pixels or percentages. They cover cell width, height, and baseline, line positions and thicknesses for underlines, strikethrough, and overlines, box-drawing and cursor strokes, cursor height, and the maximum height of Nerd Font icons. Block, hollow block, and bar cursors use the adjusted height and stay centered in the cell. The [cell metrics code](../../crates/mimux-terminal-renderer/src/metrics.rs) applies the other adjustments.
Every tab starts with the configured colors, palette, and cursor; programs may override them, and resetting the terminal restores them.
Programs show images through the kitty graphics protocol, as `kitten icat` and yazi do, including Unicode placeholder images that scroll with tmux's grid, and animated images play.
Images arrive only inline: a session runs on the server or another host, so the window refuses file, temporary-file, and shared-memory transmissions, whose paths name files on that machine.
Each image draws beneath the cell backgrounds, between them and the text, or above the text by its z-index, as in Ghostty 1.4.0, whose layout the pinned engine computes.
`image-storage-limit` caps the image bytes each screen keeps, and a tab keeps OpenGL textures for the images in its most recent frame. Closing the tab releases them.
When `background-opacity` is below 1, the window removes its background as Ghostty does. The desktop shows through the terminal, empty page, and quake tab row at the same opacity. The session window's header and tab row use [glass](agents.md#agents-panel) over the terminal. The Ask header uses the terminal's background and opacity.
The [window stylesheet](../../crates/mimux-gui/src/style.rs) derives colors from the terminal configuration for the header, tab row, quake list and notice, Ask header, and cards. The quake tab row and Ask header match the terminal background and opacity. Cards and lists use a background closer to the foreground color, and text uses a muted foreground. Entry 4 in the palette (blue) marks current and offered rows. Reloading the configuration updates these colors.
The GTK theme still draws stock widgets, such as file dialogs, while the panels, the Agents sidebar, the session window's header and tab row, the session palette, and the task picker keep their smoked glass, and the header bars' buttons and window controls their [flat look](panels.md#glass-light).

## Software rendering

To run without GPU acceleration, set `software_rendering` in the `[gui]` table of Mimux’s `config.toml` (normally `~/.config/mimux/config.toml`).

```toml
[gui]
software_rendering = true
```

Restart each affected window process. Reloading the Ghostty configuration or raising a running window keeps its current renderer.
Omit the key or set it to `false` for the [default graphics setup](launch.md#launch).
For one launch, `MIMUX_GUI_SOFTWARE_RENDERING=1 mimux-gui` selects software rendering and `MIMUX_GUI_SOFTWARE_RENDERING=0 mimux-gui` selects the default, overriding the file.

Software rendering needs Mesa’s software OpenGL 4.3 driver (llvmpipe) and its EGL vendor file.
Kitty images, [custom shaders](#custom-shaders), [shader pictures](#shader-pictures) and glass blur still work. Textures live in system memory, and the shader workshop uses the same software driver.
Animated shaders and blur can use substantial CPU time. Lower `custom-shader-fps` or turn off shader animation to reduce the load.

## Settings

The session window's Settings tab runs the [settings picker](#settings-picker), `mimux gui settings --section appearance`, on a pseudo-terminal, with the window's port and Mimux configuration.
Ctrl+Comma, Ghostty's `open_config` binding, or the palette's Settings command opens it after the session tabs, or selects it when open; it is never saved, and the desktop's tab changes leave it alone.
Quitting the picker closes the tab, and closing the tab ends the picker; a picker that fails to start or exits with an error leaves the tab stopped, with its output and Reopen.
[The settings program](../../crates/mimux-gui/src/window_shell/settings_program.rs) finds `mimux` beside `mimux-gui`, then on `PATH`.

## Settings picker

`mimux gui settings` opens the picker in any terminal, on the section its `--section` names.
`mimux ghostty settings` is a hidden alias of it, and a `[ghostty]` table in Mimux's `config.toml` supplies each `gui` setting below that the `[gui]` table leaves out, as [the settings reader](../../crates/mimux-client/src/local_server/gui_settings.rs) finds them.
It reaches the session window through [the settings bus](../../crates/mimux-gui/src/desktop_bus.rs), which the window serves on the session bus unless another process already owns its name, and changes server-owned resources, such as profile membership, through the server as the PWA does.
When mimux-gui is not running, the picker offers to open it and connects once the window answers, including a window started elsewhere; [the launcher](../../crates/mimux-cli/src/gui/launcher.rs) finds `mimux-gui` beside `mimux`, then on `PATH`.
Search, navigation, and resizing remain available while a request is pending.
Changes run one at a time; quitting waits for a change already being applied.

The picker opens on Sessions with its search focused.
Each project lists its main session, its numbered sessions that run or have a tab, such as `mimux-4`, and the lowest number neither uses, which Enter starts.
Type part of a session's name, or of its project's name, and press Enter to open the highlighted result, ranked as in [the session palette](palette.md#session-palette), which shares its search.
The highlighted row shows what Enter does: switch to an open tab, attach a running session, or start one that is not running.
Active projects outside the window's profile follow its members, dimmed and marked `outside profile`; Enter adds their project to the profile and opens the chosen session.
Ctrl+K kills the highlighted running session after a confirmation; Delete closes its tab and keeps the session.
Esc closes the confirmation, then clears the search, then quits.

In Sessions, typed characters and Backspace edit the search, so only keys with Ctrl or Alt, arrows, and other named keys run commands there.
Moving up from the first row selects the tab row, where Left and Right switch between Sessions, Profiles, Appearance, Usage, Pet, and Ask and Down returns to the section.
Tab and Shift+Tab switch sections anywhere; outside the Sessions search, 1 through 6 select those sections.
Footer actions respond to clicks, a click on the selected row performs its Enter action, the row's ✕ closes a tab, and the mouse wheel moves the selection.

In Profiles, Space activates the highlighted profile and returns to its sessions.
Enter, P, Right, or a click on `projects ›` opens the highlighted profile's projects: its members in order, then the active projects outside it, filtered by name, ID, or path.
Enter or the row's + and ✕ adds or removes the highlighted project, and Shift+Up and Shift+Down reorder it.
Ctrl+S saves the membership for every client, as the PWA's project manager does, and the window's sessions follow.
Esc clears the filter, then closes the editor and discards unsaved changes.
A save fails when another client changed the profile's projects after the editor read them; saving again replaces that change.

Appearance holds font, size, theme, padding, opacity, a shader stack, shader animation, and the tab title.
Each value comes from the Ghostty configuration until you change it.
Every value but the tab title belongs to one window, as [Saved appearance](#saved-appearance) describes: Editing, the first row, picks whether the rows below it edit the main, quake, or Ask window's, starting with the main window's.
Arrow keys or the row's ◀ and ▶ preview changes after a short debounce; Backspace or a click on `custom ↺` returns a value to the Ghostty configuration.
Ctrl+S saves; R reverts.
Closing the picker reverts unsaved changes, and the preview of a picker that exits without reverting ends.
Tab title applies immediately and has no draft: it is the server's shared tab title setting.

Usage leads with Agent rows, Detailed or Compact, how much the Agents sidebar's rows show, and Subagents, Orbiting sparks or Spark trail, how its rows [mark running subagents](agents.md#agents-panel); both show whether or not the server tracks any account.
Once accounts are tracked, Sidebar usage follows, which picks whether the Agents sidebar shows each account's fuller window or its week with the 5-hour share beside it, as [Claude and Codex usage](agents.md#claude-and-codex-usage) describes.
It then lists each Claude or Codex account the server tracks, with whether the pet's usage widget and the Agents sidebar show it now and whether it has a current sample.
Arrow keys, Enter, or the row's ◀ and ▶ cycle its choice, an account's being [Show, Hide, or Only when current](../pet.md#usage-widget); each saves at once, whether or not the pet runs, without touching the other choices or the pet's other widget settings.
The list follows the server's usage stream and keeps the last accounts while it reconnects; choices saved by another picker appear within a second.

The Pet section controls the running [desktop pet](../pet.md#settings-in-mimux-gui): visibility, size, floor, walking range, placement resets, and the usage widget’s appearance and placement.
Changes apply at once; stopped pets are reported in the picker.
The Ask section shows the [Ask window's](ask.md#ask-window) launcher and whether the picker finds it on `PATH`; arrow keys, Enter, or the row's ◀ and ▶ save the next or previous `claude` or `claude-*` program on `PATH` as `launcher` under `[ask]`, which the next conversation runs.
`mimux-gui settings` opens or raises the main window on its Settings tab, including when it first restores saved sessions.

Enter or an arrow on Shaders opens the stack editor for the window Editing names.
Left and Right move between roles, Up and Down browse the role's shaders, and Space selects one.
Trail, landscape, typing, and cursor roles hold one shader each and preview the highlighted shader live; overlays compose and apply once selected.
A cursor preview moves the terminal cursor so cursor shaders have motion to draw.
The selected stack joins the appearance draft and previews with it; Enter and Esc return to Appearance and keep the selected stack.

The `[gui.settings.keys]` table in Mimux's `config.toml` rebinds picker keys.
Each entry names a picker command and replaces its default keys with one key or a list, such as `save = ["ctrl+s", "f2"]`; an empty list unbinds the command.
See the [keymap](../../crates/mimux-cli/src/gui/ui/keymap.rs) for command names, default keys, and key syntax.
The picker refuses to start when one key reaches two commands on the same screen.
Ctrl+C always quits.

## Appearance panel

The palette's Appearance command shows or hides the Appearance panel beside the live terminal in the main or quake window; in the quake and Ask windows, Ctrl+Comma toggles it too.
It opens in the window's right-side panel slot; in the main window, the Agents sidebar stays open beside it.
Closing the slot restores the terminal's full width.

Its heading names the window that shows it.
[The grouped editor](../../crates/mimux-gui/src/appearance_panel_widget.rs) leads with the Editing row, then the Shaders, Text, Colors, Window, and Tabs groups.
Editing picks the main, quake, or Ask window whose values the groups below it edit, except the tab title every window shares; each opening of the panel starts with the window that shows it, and `•` marks each window whose values the draft changes.
Font and Theme expand into searchable full lists, and themes carry color swatches.
The Shaders group's heading carries the stack's `custom ↺`, and a row for each role follows: Landscape, Cursor, Trail, Typing, and Overlays, each saying what its shaders do and showing the picture and name of the shader the window keeps for it, or None; shaders the stack runs outside the catalog follow with a remove action.
A shader's name is its file stem in words, without a leading `cursor`.
A role's row opens the shader strip, a glass card over the bottom of the terminal: a tab per role with its count, the open role's cards, and the highlighted card's name and description.
An exclusive role's cards start with None, then its shaders by name; overlays list theirs alone.
Each card shows the shader drawn over invented terminal text, as [shader pictures](#shader-pictures) describes.
Left and Right highlight the previous or next card, and the highlighted shader of a landscape, cursor, trail, or typing role previews in place of the one kept; Up and Down show the previous or next role.
Enter or a click on a card keeps it: a shader replaces its exclusive role's, None clears the role, and an overlay turns on or off; pointing at a card changes nothing.
Backspace on a role's row clears its shaders.
A stack the panel changes keeps the Ghostty configuration's shaders outside the catalog after the catalog's, each once and as many as fit, except optional (`?`) ones: the chosen stack lists every shader as required, so one whose file went missing would stop them all.
If a font, theme, or shader list fails to load, the panel shows the error and keeps the previous list if one was loaded.
A `custom ↺` chip returns a field to the user's Ghostty value, and an amber bar marks an unsaved row.

Font, size, theme, padding, opacity, shader stack, and animation form one draft, previewed after a short debounce, or at once after a shader choice.
Save or Ctrl+S keeps all draft values; Revert drops them.
Esc closes the shader strip, returning to the kept shaders, or collapses an expanded list, then closes the panel.
Closing or replacing the panel reverts its draft as it starts to close and returns the keyboard to the terminal or the open session palette; a closed panel whose revert fails tries it again a few times.
Expanding Font or Theme focuses its search once; later preview and choice-list updates preserve focus the user moved elsewhere.
Tab reaches the native controls, which keep their ordinary keys; Ctrl+S and Esc remain panel shortcuts.
Errors appear in the panel.
Tab title mode applies immediately through the server's shared setting.

## Saved appearance

Saved choices stay in `desktop.json` beside the window's log under `gui/<port>/`, with the current saved or previewed choices generated into one Ghostty configuration for each window: `appearance-main.ghostty`, `appearance-quake.ghostty`, and `appearance-ask.ghostty`.
Each file holds its own window's font, size, theme, padding, opacity, shader stack, animation, and shader rate.
Each window loads its file after the user's Ghostty configuration, so a choice replaces even a list such as `custom-shader`; the user's Ghostty files remain untouched.
A window's value left unset keeps the Ghostty configuration's, and settings saved before each window had its own values apply them to every window.
Inherited values come from that configuration without the overlay.

[Shared appearance transactions](../../crates/mimux-gui/src/desktop/appearance/shared.rs) serialize the main window, the quake, the Ask window, and the settings bus through the port's lock.
Each transaction reads the latest saved values and preview owner; profile saves preserve appearance and appearance saves preserve the selected profile.
The quake and Ask windows edit these values even when the main window is absent.
Peer windows follow the same preview, and startup preserves a live peer's preview.
One editor previews at a time. The panel and picker each wait for the other to save or revert.
Closing a window reverts its previews. Mimux checks process identities and stops applying a preview if the window or picker that created it exits, or if the window applying it exits.
Mimux treats an empty, malformed or invalid preview file as no preview. The next transaction removes or replaces it.

[The appearance editor](../../crates/mimux-gui/src/desktop/appearance.rs) runs these transactions in-process, and [the desktop task](../../crates/mimux-gui/src/desktop.rs) runs them for the settings bus. [The panel's choice lists](../../crates/mimux-gui/src/appearance_choices.rs) include the configuration's theme directories with swatches, monospace fontconfig families, and the shader catalog the picker offers too.

Shader files come from Ghostty's shader directory, `$XDG_CONFIG_HOME/ghostty/shaders`, which the window only reads.
Set `gui.shader_catalog` in Mimux's `config.toml` to a catalog that assigns each file a role and description; a relative path resolves beside the configuration file.
Without a catalog, every shader is an overlay.
The [catalog reader](../../crates/mimux-client/src/local_server/shader_catalog.rs) parses the catalog, scans the shader directory, and limits both operations. The [catalog model](../../crates/mimux-models/src/ghostty/shader_catalog.rs) defines shader roles and selection rules.

### Shader pictures

The window's shader workshop draws each catalog shader the strip shows over invented shell output in the window's font and colors, at a moment just after a cursor jump, so landscapes show their scene and cursor, trail, and typing shaders their effect.
The window caches previews in memory and in `mimux/shader-pictures` under the user's cache directory, so they appear immediately the next time the strip opens. The cache keys include the shader path, size, and modification time, plus the font and colors. The [preview cache code](../../crates/mimux-gui/src/shader_pictures.rs) sets the cache limits.
A shader the workshop cannot draw shows its card without a picture.

## Custom shaders

By default, `custom-shader` files run as in Ghostty 1.4.0. The window compiles each with Ghostty's prelude and every Ghostty uniform through glslang and SPIRV-Cross, then runs them in configured order after the terminal draws, each reading the previous one's output as `iChannel0`.
At launch, shader translation runs while GTK starts. Configuration loading reuses those translations if the files still have the same contents.
It logs each file it translated.
When a file is missing without a `?` prefix, unreadable, or rejected by the compiler, the window logs why and, as Ghostty does, runs no shader at all, so the terminal draws as without them.
When the configured shaders change, the window keeps drawing the old ones until the new programs are ready. On the first job it starts `mimux-gui shader-workshop`, a separate process with its own OpenGL context. The workshop links the missing programs and passes them back as binaries. Linking holds the driver's locks, so OpenGL calls in the process doing the linking have to wait.
The driver may still finish a program as it first draws, which holds the window briefly, once per program.
Without the workshop's context, as on a host whose EGL lacks the surfaceless platform, or when the driver refuses its binaries, the window links the programs itself, waiting for the driver.
The window keeps the programs of the last few shaders it ran, so returning to one swaps at once, and every load reuses earlier loads' translations of the files it reads unchanged.
The [workshop controller](../../crates/mimux-gui/src/shader_workshop.rs) manages the process, queues jobs, and enforces job limits.
Shaders that read `iTime`, `iTimeDelta`, or `iFrame` animate on the display's frame clock. With `custom-shader-animation = true`, they animate while the terminal has focus. With `always`, they animate at all times.
`custom-shader-fps`, which Ghostty does not have, sets how often: the lowest rate of at least that many frames a second that divides the display's refresh evenly, or every refresh on a display refreshing at or below it, the default 60 giving 72 at 144 Hz and 60 at 60, 120, or 240 Hz; or `off` for every frame the clock offers.
While the desktop reports power saver, Mimux caps shader animation at about 30 frames per second, rounding down to a rate that divides the monitor refresh evenly. Slower configured rates still apply. Leaving power saver restores the configured pacing.
Shader authors can opt in to [specialized rendering](../../crates/mimux-terminal-renderer/src/shadertoy.rs) with a first-line comment. A cursor effect in the final pass must sample its input unchanged outside the [declared region](../../crates/mimux-terminal-renderer/src/opengl/custom_shaders/cursor_pass.rs) and while the cursor is hidden.

- `// mimux: cursor-local-cells 12` bounds the effect by the current and previous cursor rectangles plus a margin in multiples of the larger cursor dimension, with an eight-pixel minimum unit.
- `// mimux: cursor-trail-ms 500` bounds a trail around the current cursor by the distance moved. It must copy its input when either cursor is missing and once the declared time has elapsed. After drawing the clearing frame Mimux stops requesting animation frames unless another effect needs them.
- `// mimux: background` defines `MIMUX_BACKGROUND` for shaders that implement [independent lighting](../../crates/mimux-terminal-renderer/src/opengl/custom_shaders/background.rs). In power saver the first pass can cache light that depends on time and resolution. With negative `iChannelResolution[1].x` it writes the lighting into a full-size RGB10_A2 texture. With a positive value it reads that texture on sampler binding 2 and combines it with the current terminal. With zero or without the define it draws both together.

When the [Agents sidebar](agents.md#agents-panel), a [panel](panels.md#panels), the [session palette](palette.md#session-palette), or the [task picker](task-picker.md#task-picker) appears over the terminal, the renderer [blurs the shader image](../../crates/mimux-terminal-renderer/src/opengl/glass.rs) beneath it. Ghostty has no equivalent for these overlays or for glass cards. Shaders still receive the whole surface as `iResolution`, while the text grid sits beside the sidebar. During a fade or slide, the renderer [reuses the last shader frame](../../crates/mimux-terminal-renderer/src/opengl/held_output.rs) between shader updates, preserving the `custom-shader-fps` rate.
Anything that changes the terminal still draws at once, and time-reading uniforms keep real time; `iFrameRate` stays Ghostty's constant 60.
`iTime` counts seconds from the first frame the window drew with its current shaders, and `iTimeCursorChange` and `iTimeFocus` read the same clock.
Unlike Ghostty, the window moves that start forward after a pause in drawing, or after a long uninterrupted run, so the 32-bit float `iTime` stays small enough for animations to stay smooth in a window open for days.
Differences such as `iTime - iTimeCursorChange` keep their value across the move, a cursor change or focus gain from before the new start reads 0, and an animation that follows `iTime` itself skips once when the start moves without a pause.
See the [shader clock code](../../crates/mimux-terminal-renderer/src/shadertoy/uniforms.rs) for when and by how much it advances the start time.
Other shaders, and every shader under `false`, draw only when the terminal changes.
A shader preview can simulate typing and cursor jumps at a steady interval in cells near the real cursor. Cursor and trail shaders receive that motion through `iCurrentCursor`, `iPreviousCursor`, their colors, and `iTimeCursorChange`. The window draws each step and animates as if focused. The session's cursor, input, and program are unaffected.
Ending the motion returns the uniforms to the drawn cursor.
The [cursor preview code](../../crates/mimux-terminal-renderer/src/shadertoy/cursor_motion.rs) sets the simulated cursor's path and timing.
The GUI [loads the shader files](../../crates/mimux-gui/src/custom_shaders.rs) and the renderer [translates the shader source](../../crates/mimux-terminal-renderer/src/shadertoy.rs).
