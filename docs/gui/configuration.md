# Configuration

mimux-gui takes its look and keybindings from three places:

- **Settings**, inside the window, for the choices you change often. Press Ctrl+Comma.
- **Your Ghostty configuration**, for everything else about the terminal. Settings you save in mimux-gui win over it and never edit it.
- **Mimux's `config.toml`**, normally `~/.config/mimux/config.toml`, for [Mimux's own options](#options-in-mimuxs-configtoml).

## Settings

Ctrl+Comma, or **Settings** in the palette, opens the Settings tab on its Appearance section. `mimux gui settings` opens the same picker in any terminal, on its Sessions section, and `mimux-gui settings` opens the window on the tab.
The quake and Ask windows have no Settings tab. Ctrl+Comma opens their [Appearance panel](#appearance-panel) instead.

### Settings picker

| Section | What you change there |
| -- | -- |
| Sessions | Open, start, close, or kill sessions, as in the [palette](palette.md) |
| Profiles | Switch profiles with Space, or edit a profile's projects with Enter |
| Appearance | Font, size, theme, padding, opacity, shaders, and tab titles |
| Usage | Agents sidebar rows and [plan usage](agents.md#claude-and-codex-usage) |
| Pet | The [desktop pet](../pet.md#settings-in-mimux-gui) and its usage widget |
| Ask | The program the [Ask window](ask.md) starts Claude Code with |

| Key | Does |
| -- | -- |
| Tab, Shift+Tab, or 1 to 6 | Switches sections. In Sessions, digits go to the search |
| Up, Down | Moves between rows |
| Left, Right | Changes the value |
| Backspace | Returns an appearance value to your Ghostty configuration |
| Ctrl+S, R | Saves or reverts appearance changes |
| Esc | Goes back a step, then quits |
| Ctrl+C | Quits |

Appearance values preview in the window as you change them, and unsaved ones revert when you leave. The **Editing** row picks which window you are changing, since the session, quake, and Ask windows each have their own look. The tab title is shared by every client and saves at once, and so do the choices under Usage, Pet, and Ask.

If mimux-gui is not running, the picker offers to open it. Quitting the picker closes the Settings tab.

To change the picker's keys, name a command and its key or keys in Mimux's `config.toml`. An empty list removes a command's keys. See [the keymap](../../crates/mimux-cli/src/gui/ui/keymap.rs) for every name:

```toml
[gui.settings.keys]
save = ["ctrl+s", "f2"]
```

The picker refuses to start when one key would do two things on the same screen.

### Appearance panel

The palette's **Appearance** command opens the same choices in a panel beside the terminal, with theme swatches and pictures of each shader.

- An amber bar marks a row with an unsaved change, and **custom ↺** returns a value to your Ghostty configuration.
- **Save** or Ctrl+S keeps all changes. **Revert**, or closing the panel, drops them.
- A row under **Shaders** opens a strip of cards along the bottom of the terminal. Left and Right preview a shader, Enter keeps it, and Up and Down change its kind.

One editor previews at a time: while the picker has unsaved changes, the panel waits for you to save or revert them, and the other way round.

## Ghostty configuration

mimux-gui reads `config` and then `config.ghostty` in `~/.config/ghostty`, with their includes, as Ghostty does. It follows Ghostty 1.4.0 and does not need Ghostty installed.
Saving any of these files, or a theme or shader they use, updates open windows. Ctrl+Shift+Comma reloads by hand. If the new font cannot be loaded, the window keeps the previous configuration.

A small example:

```text
font-family = JetBrains Mono
font-size = 12
theme = my-theme
keybind = ctrl+shift+a=toggle_tab_overview
```

- **Themes** come from `~/.config/ghostty/themes` and from an installed Ghostty, found on your `PATH` or through `GHOSTTY_RESOURCES_DIR`. A theme can also be a full path. Without Ghostty, put theme files in the first folder yourself. A `light:…,dark:…` theme uses its dark half.
- **Fonts:** without `font-family`, the window uses JetBrains Mono if it is installed, else your system's monospace font. Nerd Font icons and emoji are built in.
- **Transparency** follows `background-opacity`. The header and tab row keep their own dark tint.
- **Images** work for programs that use the kitty graphics protocol, such as `kitten icat` and yazi, as long as they send the image itself rather than a file path.

The [log](launch.md#log-files-and-saved-state) names settings mimux-gui does not apply, unknown keys, and invalid values, with their file and line. [The configuration models](../../crates/mimux-models/src/ghostty/config.rs) list every supported key.

## Custom shaders

Shaders are small GPU programs that draw effects over the terminal. mimux-gui runs Ghostty's `custom-shader` files, in order. If one is missing or does not compile, none run and the log says why. Put a `?` before a path to allow it to be missing.

| Setting | Values |
| -- | -- |
| `custom-shader-animation` | `true` animates while the terminal has focus, `always` at all times, and `false` redraws only when the terminal changes |
| `custom-shader-fps` | The animation rate, 60 by default, rounded to one your display can show evenly, or `off` for no limit. Ghostty itself does not have this setting |

When your desktop is in power saver mode, animation drops to about 30 frames per second.

The Appearance choices list the shaders in `~/.config/ghostty/shaders`. To sort them into landscape, cursor, trail, typing, and overlay shaders with descriptions, point `shader_catalog` under `[gui]` in Mimux's `config.toml` at a [catalog file](../../crates/mimux-client/src/local_server/shader_catalog.rs). A relative path starts beside `config.toml`. You can use one shader of each kind and any number of overlays. Without a catalog, every shader counts as an overlay.

If you write shaders, [three first-line comments](../agents/gui.md#shader-directives) let mimux-gui redraw less.

## Software rendering

mimux-gui draws with OpenGL 4.3 on your GPU. If that fails or misbehaves, let the processor draw instead:

```toml
[gui]
software_rendering = true
```

Then close and start each window again. To try it for one launch, run `MIMUX_GUI_SOFTWARE_RENDERING=1 mimux-gui`. A value of `0` turns it off for that launch.

It needs Mesa's software driver (llvmpipe) with OpenGL 4.3. Everything still works, but animated shaders and blur can use a lot of processor time. Lower `custom-shader-fps` or turn off shader animation if they do.

## Options in Mimux's config.toml

| Key | What it sets |
| -- | -- |
| `software_rendering` under `[gui]` | [Drawing without the GPU](#software-rendering) |
| `open_link` under `[gui]` | [The command that opens links](input.md#links) |
| `shader_catalog` under `[gui]` | [Shader kinds and descriptions](#custom-shaders) |
| `[gui.settings.keys]` | [Keys of the settings picker](#settings-picker) |
| `[quake]` | [Where the quake docks](quake.md#docking) and its [startup projects](quake.md#startup-projects) |
| `[ask]` | [The Ask window's program, model, and permissions](ask.md#choosing-the-model-and-permissions) |
| `[[usage.accounts]]` | [Claude and Codex accounts to follow](agents.md#claude-and-codex-usage) |
