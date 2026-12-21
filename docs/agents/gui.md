# Native terminal work

[The GUI guide](../gui.md) owns what the user sees and does. This page holds the implementation contracts behind it.
[Architecture](architecture.md#native-terminal-boundaries) lists crate boundaries and [mimux-gui checks](gui-checks.md) the scenes and tests to run.

## Source owners

| Feature | Source |
| -- | -- |
| Window identity: application IDs, launcher entry names, log names | [Window roles](../../crates/mimux-gui/src/window_role.rs) and the [desktop entry encoder](../../crates/mimux-wire/src/desktop_entry.rs) |
| Launch, single instance, session forwarding | [Application](../../crates/mimux-gui/src/application.rs), [open routing](../../crates/mimux-gui/src/open_route.rs), and [local server discovery](../../crates/mimux-client/src/local_server.rs) |
| Server connection and lost-server retries | [Server updates](../../crates/mimux-gui/src/desktop/server_updates.rs) and [shared controller code](../../crates/mimux-gui/src/controller.rs) |
| Profile and project edits from other clients | [Catalog refresh](../../crates/mimux-gui/src/desktop/catalog_refresh.rs) |
| Profile selector | [Profile selector](../../crates/mimux-gui/src/window_shell/profile_selector.rs), which counts other profiles' tabs each time it opens |
| Tab row: fitting, content, glow, dragging, animation | [Fit](../../crates/mimux-gui/src/tab_row/tab_fit.rs), [content](../../crates/mimux-gui/src/tab_row/tab_content.rs), [glow](../../crates/mimux-gui/src/tab_row/tab_glow.rs), [drag](../../crates/mimux-gui/src/tab_row/tab_drag.rs), [motion](../../crates/mimux-gui/src/tab_row/tab_motion.rs), and [strip layout](../../crates/mimux-gui/src/tab_row/strip_layout.rs) |
| Tab marks and host monograms | [The shared session mark](../../crates/mimux-models/src/agents/session_mark.rs) and [host monograms](../../crates/mimux-gui/src/window_shell/host_monogram.rs) |
| Tabs of sleeping hosts | [Host shelf](../../crates/mimux-gui/src/window_shell/host_shelf.rs) |
| Tab menu and status cards | [Tab menu](../../crates/mimux-gui/src/window_shell/tab_menu.rs) and [status card](../../crates/mimux-gui/src/window_shell/status_card.rs) |
| Session palette | [Search ranking](../../crates/mimux-models/src/terminal_catalog/search.rs) and [keys](../../crates/mimux-gui/src/palette_keys.rs) |
| Catalog editor | [Editor model](../../crates/mimux-gui/src/window_shell/catalog_editor.rs), [card view](../../crates/mimux-gui/src/catalog_editor_view.rs), [server requests](../../crates/mimux-gui/src/desktop/catalog_editor.rs), and [keys](../../crates/mimux-gui/src/catalog_editor_keys.rs) |
| Task picker | [Picker model](../../crates/mimux-gui/src/window_shell/task_picker.rs), [task ranking](../../crates/mimux-models/src/task_tracker/search.rs), [keys](../../crates/mimux-gui/src/task_picker_keys.rs), and [desktop calls](../../crates/mimux-gui/src/desktop/task_picker.rs) |
| Agents sidebar | [Panel model](../../crates/mimux-gui/src/window_shell/agents.rs), [thread grouping](../../crates/mimux-models/src/agents/thread_zones.rs), [app items](../../crates/mimux-gui/src/window_shell/agents/app_items.rs), [rows](../../crates/mimux-gui/src/window_shell/agents/rows.rs), [closed search](../../crates/mimux-gui/src/window_shell/agents/closed_search.rs), [view](../../crates/mimux-gui/src/agents_panel.rs), and [Resume dialog](../../crates/mimux-gui/src/agents_resume_modal.rs) |
| Agent marks and usage meters | [Icon renderer](../../crates/mimux-gui/src/harness_icon.rs), [shared icon model](../../crates/mimux-models/src/agents/harness_mark.rs), [subagent marks](../../crates/mimux-gui/src/agents_panel/subagent_mark.rs), and [usage thresholds](../../crates/mimux-gui/src/agents_panel/usage.rs) |
| Branches panel | [Panel model](../../crates/mimux-gui/src/window_shell/agents/branches.rs), which shares requests and notices with the Agents panel, [branch status rules](../../crates/gtl-models/src/projects/branches.rs), [view](../../crates/mimux-gui/src/branches_panel.rs), and [stylesheet](../../crates/mimux-gui/src/branches_panel.css) |
| Quake | [Controller](../../crates/mimux-gui/src/quake.rs), [session list](../../crates/mimux-gui/src/quake/list.rs), [list overlay](../../crates/mimux-gui/src/quake_overlay.rs), [list keys](../../crates/mimux-gui/src/quake_keys.rs), [dock](../../crates/mimux-gui/src/quake/dock.rs), and [host edge](../../crates/mimux-gui/src/host_edge.rs) |
| Quake startup projects and placement | [List reader](../../crates/mimux-client/src/local_server/quake.rs), [project matching](../../crates/mimux-application/src/ghostty/resolve_quake_startup_projects.rs), [session opening](../../crates/mimux-gui/src/quake/startup.rs), and [placement parser](../../crates/mimux-client/src/local_server/quake/placement.rs) |
| Local shells | [Local shell controller](../../crates/mimux-gui/src/window_shell/local_shell.rs) and its [tab limit](../../crates/mimux-gui/src/window_shell/tabs.rs) |
| Needs-you inbox | [Inbox model](../../crates/mimux-gui/src/window_shell/agents/inbox.rs), [jump order](../../crates/mimux-gui/src/window_shell/agents/jumps.rs), [sheet](../../crates/mimux-gui/src/agents_inbox_sheet.rs), and [keys](../../crates/mimux-gui/src/inbox_keys.rs) |
| Ask window | [Ask task](../../crates/mimux-gui/src/ask.rs), [launch command and defaults](../../crates/mimux-models/src/ask.rs), and [built-in persona and settings](../../crates/mimux-gui/src/ask) |
| Git window | [GTK views](../../crates/mimux-gui/src/git_window.rs), [view models](../../crates/mimux-gui/src/git_viewer.rs), and the [server's launch command](../../crates/mimux-server/src/git_module.rs) |
| Keyboard, mouse, and clipboard | [Terminal input](../../crates/mimux-gui/src/tab_terminal/user_input.rs), [keybindings](../../crates/mimux-gui/src/keybindings.rs), [tab swipes](../../crates/mimux-gui/src/terminal_input/tab_swipe.rs), and [desktop clipboard](../../crates/mimux-gui/src/desktop_clipboard.rs) |
| Ctrl+clicked links and paths | [Link opener](../../crates/mimux-gui/src/link_opener.rs), [click targets](../../crates/mimux-models/src/terminal/link_click.rs), and the [shared opener](../../crates/mimux-client/src/local_server/open_link.rs) |
| Uploads and copies of remote files | [Upload card](../../crates/mimux-gui/src/window_shell/uploads.rs), [desktop uploads](../../crates/mimux-gui/src/desktop/uploads.rs), and [remote file cache](../../crates/mimux-gui/src/remote_file_copies.rs) |
| Panels, menus, and choice lists | [Overlay layer](../../crates/mimux-gui/src/overlay_layer.rs) with its [placement](../../crates/mimux-gui/src/overlay_layer/placement.rs), [pointer handling](../../crates/mimux-gui/src/overlay_layer/pointer_gate.rs), [item keys](../../crates/mimux-gui/src/overlay_layer/item_keys.rs), and [text menu](../../crates/mimux-gui/src/overlay_layer/text_menu.rs), and the [choice button](../../crates/mimux-gui/src/choice_button.rs) |
| Glass and light | [Glass look](../../crates/mimux-gui/src/glass_look.rs), [top bar layout](../../crates/mimux-gui/src/top_bar.rs), [lighting](../../crates/mimux-gui/src/glass_light.rs), [grain](../../crates/mimux-gui/src/glass_light/grain.rs), and the [window](../../crates/mimux-gui/src/style.css), [glass](../../crates/mimux-gui/src/glass_light/glass.css), and [header button](../../crates/mimux-gui/src/glass_light.css) stylesheets |
| Motion | [Animation code](../../crates/mimux-gui/src/motion.rs), which sets durations and updates each surface on its window's frame clock |
| Settings tab and picker | [Settings program](../../crates/mimux-gui/src/window_shell/settings_program.rs), [settings reader](../../crates/mimux-client/src/local_server/gui_settings.rs), [settings bus](../../crates/mimux-gui/src/desktop_bus.rs), [launcher](../../crates/mimux-cli/src/gui/launcher.rs), and [keymap](../../crates/mimux-cli/src/gui/ui/keymap.rs) |
| Appearance panel | [Grouped editor](../../crates/mimux-gui/src/appearance_panel_widget.rs) and its [choice lists](../../crates/mimux-gui/src/appearance_choices.rs) |

Palette, catalog editor, task picker, and inbox keys are fixed, since Ghostty has no keybinding actions for them.
In the task picker they come before window keybindings such as Ghostty's Alt+1 and Ctrl+Enter.
The catalog editor's window actions are `win.edit-profile` and `win.new-profile`.

## Processes and launcher entries

Each window role is its own process and single-instance application per port, so GNOME places, raises, and tracks the roles separately. [The user guide](../gui/launch.md#log-files-and-saved-state) lists their application IDs.
A launch against a running window forwards the launcher's activation token, so the shell lets the window take focus.

The first launch registers a launcher entry under `$XDG_DATA_HOME/applications`, named after the application ID, with [a logo for each role](../../crates/mimux-gui/src/launcher_entry/). The browser client uses [a separate icon](../../crates/mimux-browser/src/app/assets/app-icon.svg).
The entry runs the launching executable with the same Mimux configuration and port.
The session window also registers the quake's entry, so Mimux Shell can launch a quake that never ran. The quake's and Ask window's entries stay out of application menus.
A changed entry is rewritten once the window closes: GNOME Shell keeps an open window bound to the entry it loaded, and a rewrite would separate the window from its pinned launcher.

The session window hands a session outside every project to the quake by calling `mimux-gui quake open` through the quake's launcher entry with an activation token.
`mimux-gui open` decides that route before the session window starts or raises. If the server does not say in time where the session belongs, the session window opens it.

The git window connects to the git module's viewer services through its server's [local socket](backend.md#local-socket). `gtl diff` makes the server start it in a separate systemd user scope, so it survives server restarts. A server started with `--hermetic` opens no window.

## State files

Each file is in `gui/<port>/` beside the Mimux configuration. Readers ignore unknown fields and treat missing ones as empty.

| File | Holds |
| -- | -- |
| `desktop.json` | The session window's profile and the saved appearance |
| `window.json` | The Agents sidebar's visibility and width, pinned sessions, whether the Closed list is open, and whether the Branches panel is open |
| `quake.json` | The quake's sessions, the last one shown, the session started for each startup project, and its profile |
| `quake-sizes.json` | The quake's size for each monitor, by connector, up to [a limit](../../crates/mimux-gui/src/quake/dock.rs) |
| `ask.json` and `ask/` | Each Ask conversation's session, and its context pointer |
| `ask-summons.tsv` | [A row of timings](../../crates/mimux-gui/src/ask.rs) for each Ask summon, kept across launches |
| `task_picker.json` | The task picker's last options and recent values |
| `appearance-main.ghostty`, `appearance-quake.ghostty`, `appearance-ask.ghostty` | [Generated appearance configuration](#appearance-transactions) |

A corrupt `ask.json` or `quake.json` stops its window from starting, and the launch's notification names the file.

## Launch diagnostics

When a window first draws a session's output, it logs the milliseconds from process start to each milestone: GTK startup, reading sessions, loading the terminal configuration, mapping the window, starting the renderer, attaching the terminal, and drawing that frame. It also logs how long configuration loading, shader translation and compilation, and renderer startup took.
A [slow first frame](../../crates/mimux-gui/src/launch_timing.rs) logs at warning level, which the default filter keeps. So does an attachment that is [slow to bring output](../../crates/mimux-gui/src/tab_terminal/attachment_timing.rs). `MIMUX_LOG=mimux_gui=info` logs every attachment's steps and each change in whether the window shows.
The Ask window logs how long each summon took, whether each raise had an activation token, a raise Mimux Shell refused, and each window whose context it could not read.

## Drawing

GTK draws the window with desktop OpenGL by default. Before GTK starts, [the rendering environment](../../crates/mimux-gui/src/gdk_environment.rs) disables OpenGL ES and, unless `GSK_RENDERER` names a renderer, Vulkan.
The terminal renders on its own thread and in its own OpenGL context, on the same GPU as GTK. It passes GTK frames as DMABUFs, GPU buffers that GTK can display without copying. If the driver or GTK cannot share them, the terminal reads frames back into memory and logs the fallback once.
While the terminal's background is opaque, its DMABUFs reach GTK [without an alpha channel](../../crates/mimux-gui/src/render_thread/exchange.rs), so GTK draws them without blending.
With [software rendering](../gui/configuration.md#software-rendering), GTK draws with Cairo and the terminal uses Mesa's software OpenGL independently of the display driver. It hands GTK frames in memory, overriding `GSK_RENDERER` and `MIMUX_GUI_FRAME_HANDOFF`.
Local shells, the settings picker, and programs that open Ctrl+clicked links start without `GDK_DEBUG`, `GDK_DISABLE`, `GSK_RENDERER`, or the software rendering switch, and keep the caller's original driver and frame handoff variables.

The quake opens its tabs before its window maps, starting the terminal of the session it shows first, so they attach while the window and its renderer start. `mimux-gui ask --background` initializes the renderer off screen, so the first toggle just raises the window.

The tab glow sits beneath the label and the amber or red tint for a waiting or failed agent.
A side panel resizes the terminal and its session once when it opens and once when it closes; the Agents sidebar's drag reflows the text once, as the drag ends. While the keyboard is in the sidebar, the terminal animates its shader as if it had the keyboard.

## Fonts and layout

Fonts and padding scale as in Ghostty 1.4.0's GTK window: the monitor's scale times the desktop's text scaling sets the resolution. Under fractional scaling the terminal draws one pixel of its picture to each of the monitor's.
[The surface layout](../../crates/mimux-gui/src/surface_layout.rs) puts leftover height below the grid unless `window-padding-balance` centers it. The first row starts at the top padding, and the last ends less than a row short of the bottom edge or the quake's tab row. A bar extended to the window edge by `window-padding-color`, such as a tmux status line, stays one row tall only at the top.
[The cell metrics](../../crates/mimux-terminal-renderer/src/metrics.rs) apply the `adjust-*` settings. Block, hollow block, and bar cursors use the adjusted height and stay centered in the cell.
Box-drawing, block, braille, Powerline, and legacy computing characters, underlines, and cursors are drawn to fit the cell rather than taken from a font. [The built-in fonts' provenance](../../crates/mimux-terminal-renderer/fonts/PROVENANCE) records sources and licenses.
A tab keeps OpenGL textures for the images in its most recent frame and releases them when it closes.
[The window stylesheet](../../crates/mimux-gui/src/style.rs) derives the header, tab row, quake list, Ask header, and card colors from the terminal configuration. Entry 4 in the palette (blue) marks current and offered rows.

## Input compared with Ghostty

The reference is Ghostty 1.4.0. The [terminal input code](../../crates/mimux-gui/src/tab_terminal/user_input.rs) lists the defaults used for input settings the configuration does not reach.

- XKB can map a physical key to a modifier Ghostty has no key code for, such as right Alt to AltGr's `ISO_Level3_Shift` or Delete to `Mode_switch`. As in Ghostty, those key events are suppressed, so a program that asks the kitty keyboard protocol to report every key does not see AltGr as Right Alt.
- The input method learns where the cursor's line is at each key press, when a composition starts or changes, and when the terminal gains focus, so candidate lists open above or below the line. Composed text that would run past the last column shifts left to end on it.
- For `mouse-shift-capture`, `false` and `true` choose for programs that do not ask through XTSHIFTESCAPE, and `never` and `always` ignore what they ask.
- A wheel notch moves the same rows at any display scale. Ghostty multiplies notches by the monitor's scale, so at 200% each moves twice the rows.
- Sideways scrolling sends a press per notch, or per cell width on a touchpad, accumulating fractions the way Ghostty's core handles precision scrolling. Ghostty scales and rounds each event independently, which drops small fractions and can flood a program with presses.
- mimux-gui asks before pasting the sequence that ends a bracketed paste, as Ghostty does, although a paste sends its escape as a space and so cannot end the brackets early.
- Programs that enable Kitty paste events (mode 5522) still receive an ordinary paste. Ghostty sends an event that tells the program to read the paste through Kitty's clipboard protocol. tmux 3.8 passes neither the mode nor the protocol to the window. herdr-core passes both but rejects the program's clipboard read before the window can answer, which would lose the paste.
- herdr-core answers a Kitty clipboard write with ENOSYS itself, ahead of the window's answer, although the window still stores the text.
- Programs that enable visibility reports (mode 2033) learn when the tab hides and shows. tmux 3.8 does not pass the mode on, so the reports reach programs on herdr-core tabs.
- A binding made only of actions mimux-gui does not perform leaves its key to the program, where Ghostty would consume it.

When Mimux Shell runs, [its `Copy` method](gnome-shell.md#contract) places every copy. The desktop clipboard code falls back to GTK, where GNOME on Wayland requires keyboard focus and input newer than another application's copy.

Images arrive only inline through the kitty graphics protocol. The window refuses file, temporary-file, and shared-memory transmissions, whose paths name files on the session's machine. Each image draws beneath the cell backgrounds, between them and the text, or above the text by its z-index.

## Hidden windows and tabs

[The visibility check](../../crates/mimux-gui/src/session_window/visibility.rs) is shared by the session, quake, and Ask windows. A window counts as hidden while it is unmapped, minimized, or suspended, or after the compositor keeps it off all monitors for a moment. On GNOME under Wayland that includes windows on another workspace and minimized windows GTK still reports as visible. Under X11 a window on another workspace counts as visible.
A hidden tab stops sizing its session's windows, so the clients that show the session size it.
In the session window, a hidden tab on another host detaches after [the shared grace period](../../crates/mimux-transport/src/pause.rs). The quake keeps its remote tabs attached.

## Configuration reload

[The configuration watcher](../../crates/mimux-gui/src/config_reload.rs) follows every file it read or looked for, including missing default files, optional includes, theme files, and custom shaders. [The reload schedule](../../crates/mimux-gui/src/config_reload/reload_schedule.rs) waits until the files stop changing for a moment, and reloads at once when the appearance editor replaces the window's own appearance file.
A reload applies fonts, colors, the palette, padding, the cursor, background opacity, custom shaders, keybindings, input settings, `tab-inherit-working-directory`, the image storage limit, and the Kitty clipboard write limit. As in Ghostty, programs keep colors they set themselves, a font size a keybinding chose stays, and a key sequence or key table in progress ends.
[The configuration models](../../crates/mimux-models/src/ghostty/config.rs) list the supported keys.

## Settings picker

The Settings tab runs `mimux gui settings --section appearance` on a pseudo-terminal, with the window's port and Mimux configuration. The picker reaches the window through the settings bus on the session bus, and changes server-owned resources, such as profile membership, through the server. A profile save fails when another client changed the profile after the editor read it.
`mimux ghostty settings` is a hidden alias, and a `[ghostty]` table in `config.toml` supplies each `gui` setting the `[gui]` table leaves out.

## Appearance transactions

Saved choices live in `desktop.json`, and the current saved or previewed choices are generated into one Ghostty configuration file for each window, which loads after the user's own. A choice therefore replaces even a list such as `custom-shader`, and the user's files stay untouched.
Settings saved before each window had its own values apply to every window.

[Shared appearance transactions](../../crates/mimux-gui/src/desktop/appearance/shared.rs) serialize the session window, the quake, the Ask window, and the settings bus through the port's lock.
Each transaction reads the latest saved values and preview owner. Profile saves preserve appearance, and appearance saves preserve the selected profile.
The quake and Ask windows edit these values even when the session window is absent. Peer windows follow the same preview, and startup preserves a live peer's preview.
One editor previews at a time, and closing a window reverts its previews. Mimux checks process identities and stops applying a preview if the window or picker that created it exits, or if the window applying it exits. A closed panel whose revert fails tries again a few times.
An empty, malformed, or invalid preview file counts as no preview, and the next transaction removes or replaces it.
[The appearance editor](../../crates/mimux-gui/src/desktop/appearance.rs) runs these transactions in-process, and [the desktop task](../../crates/mimux-gui/src/desktop.rs) runs them for the settings bus.
A changed shader stack keeps the Ghostty configuration's shaders outside the catalog after the catalog's, each once and as many as fit, except optional (`?`) ones: the chosen stack lists every shader as required, so one whose file went missing would stop them all.

## Custom shaders

The window compiles each file with Ghostty's prelude and uniforms through glslang and SPIRV-Cross. [Loading](../../crates/mimux-gui/src/custom_shaders.rs) and [translation](../../crates/mimux-terminal-renderer/src/shadertoy.rs) have separate owners.

- Shader translation runs while GTK starts, and configuration loading reuses it when the files still have the same contents.
- When the shaders change, the window keeps drawing the old ones until the new programs are ready. [The workshop controller](../../crates/mimux-gui/src/shader_workshop.rs) starts `mimux-gui shader-workshop` on the first job. It links missing programs in its own OpenGL context and passes them back as binaries, since linking holds driver locks that OpenGL calls in the same process wait for. The driver may still finish a program as it first draws, which holds the window briefly, once per program.
- Without the workshop's context, as on a host whose EGL lacks the surfaceless platform, or when the driver refuses its binaries, the window links the programs itself.
- The window keeps the programs of the last few shaders it ran, so returning to one swaps at once.
- `custom-shader-fps` takes the lowest rate of at least that many frames a second that divides the display's refresh evenly, or every refresh on a display at or below it. The default of 60 gives 72 at 144 Hz and 60 at 60, 120, or 240 Hz.
- `iTime`, `iTimeCursorChange`, and `iTimeFocus` share one clock that starts at the first frame drawn with the current shaders. [The shader clock](../../crates/mimux-terminal-renderer/src/shadertoy/uniforms.rs) moves that start forward after a pause in drawing or a long uninterrupted run, so the 32-bit float stays precise. Differences between the three keep their value across the move, a cursor change or focus gain from before the new start reads 0, and an animation that follows `iTime` itself skips once. `iFrameRate` stays Ghostty's constant 60.
- Shaders receive the whole surface as `iResolution`, while the text grid sits beside the Agents sidebar.
- [Glass blur](../../crates/mimux-terminal-renderer/src/opengl/glass.rs) applies beneath the sidebar, panels, palette, and task picker. During a fade or slide, the renderer [reuses the last shader frame](../../crates/mimux-terminal-renderer/src/opengl/held_output.rs) between shader updates, preserving the frame rate cap.
- [The cursor preview](../../crates/mimux-terminal-renderer/src/shadertoy/cursor_motion.rs) simulates typing and cursor jumps through `iCurrentCursor`, `iPreviousCursor`, their colors, and `iTimeCursorChange`, leaving the session's cursor, input, and program alone.
- [Shader pictures](../../crates/mimux-gui/src/shader_pictures.rs) are cached in memory and under the user's cache directory in `mimux/shader-pictures`, keyed by the shader's path, size, and modification time, the font, and the colors.
- [The catalog reader](../../crates/mimux-client/src/local_server/shader_catalog.rs) parses the catalog, scans the shader directory, and limits both. [The catalog model](../../crates/mimux-models/src/ghostty/shader_catalog.rs) defines roles and selection rules.

### Shader directives

A shader's first line can opt in to [specialized rendering](../../crates/mimux-terminal-renderer/src/shadertoy.rs) that costs less GPU time. A cursor effect in the final pass must sample its input unchanged outside the [declared region](../../crates/mimux-terminal-renderer/src/opengl/custom_shaders/cursor_pass.rs) and while the cursor is hidden.

- `// mimux: cursor-local-cells 12` bounds the effect by the current and previous cursor rectangles plus a margin in multiples of the larger cursor dimension, with an eight-pixel minimum unit.
- `// mimux: cursor-trail-ms 500` bounds a trail around the current cursor by the distance moved. It must copy its input when either cursor is missing and once the declared time has elapsed. After drawing the clearing frame Mimux stops requesting animation frames unless another effect needs them.
- `// mimux: background` defines `MIMUX_BACKGROUND` for shaders that implement [independent lighting](../../crates/mimux-terminal-renderer/src/opengl/custom_shaders/background.rs). In power saver the first pass can cache light that depends on time and resolution. With negative `iChannelResolution[1].x` it writes the lighting into a full-size RGB10_A2 texture. With a positive value it reads that texture on sampler binding 2 and combines it with the current terminal. With zero or without the define it draws both together.

## Agent answers and task adds

An answer names the state it answers, so an agent that moved on reports that instead of typing into the dialog. Closing or reopening a thread waits for the server's save before it accepts another review of the same thread.
Resuming goes through [the resume use case](../../crates/mimux-application/src/agents/resume_agent_thread.rs), and [the row model](../../crates/mimux-gui/src/window_shell/agents/rows.rs) decides each row's light and time mark.

If pwf never answers a request to add a task, retrying with the same text reuses the request ID, so pwf adds the task at most once.

## Ask conversations

Each conversation runs in a scratch session named `ask`, or `ask-<session>` after a project's main session, with a number added while that name runs. A project's conversation also mounts the project's directory, whose `CLAUDE.md` loads.
The launch command starts with a space, to stay out of the history of shells that ignore such lines, and clears the screen before starting Claude Code.
`mimux-gui ask toggle` uses the `context` action on the session bus to find the focused session or quake window on its port and the session in its active tab. A window from a build that lacks the action answers no context, and Ask shows the plain conversation.
Each summon writes the project, session, and host of that tab to the conversation's context pointer. The `UserPromptSubmit` hook, `mimux ask context`, hands it to Claude Code with the next prompt after it changed and with the first prompt of each new conversation.
If the server cannot type the launch command, Ask ends the session it created, so a retry can reuse the name.
Under Wayland, raising a window requires an activation token. GNOME custom shortcuts supply none, so a running Ask window asks Mimux Shell to raise it, and falls back to the launcher's token when the extension is unavailable or too old.
`just update` stops the quake and Ask windows and leaves the session window running. Once the server runs the new build, it starts an Ask window that ran in GNOME again, minimized, in that window's desktop session.
