# Ask window

The Ask window is a Claude Code conversation one key away, for questions about the project in front of you. Each project has its own conversation, and there is a plain one for everything else. It is experimental and needs [Claude Code](https://code.claude.com/docs/en/overview).

## Opening it

Bind a key to `mimux-gui ask toggle`. In GNOME, open Settings, Keyboard, View and Customize Shortcuts, Custom Shortcuts, and use this command, which finds `mimux-gui` through your login shell's `PATH`:

```sh
sh -lc 'exec mimux-gui ask toggle'
```

For Hyprland, Sway, and KDE Plasma, see [keybindings on other desktops](quake.md#keybindings-on-other-desktops).

Press the key while a session or quake window has focus, and Ask opens the conversation for that tab's project. From any other window, it opens the plain one. Press it again to minimize Ask.
Closing the window also only minimizes it. `mimux-gui ask stop` ends the window, and its conversations keep running for the next time.

The first time, Claude Code asks whether you trust the Ask folder, with "No, exit" preselected. Choose **Yes**. Pressing Enter on "No, exit" ends the conversation and minimizes the window. This happens once on each computer.

## Conversations

Ask tells Claude Code which project and session you came from, so "this session" means the tab you were looking at. It updates that with your next prompt after you switch tabs.
Exiting Claude Code ends the conversation, and the next summon starts a fresh one.
If Claude Code is not on your `PATH`, the window stays open and says so. Install it, then open Ask again.

Conversations appear in the [Agents sidebar](agents.md) like any other agent. They run in sessions named `ask`, or `ask-‹session›` for a project.
Ask has no tabs, palette, or sidebar. Ctrl+Comma opens its [Appearance panel](configuration.md#appearance-panel).

`mimux-gui ask --background` starts Ask minimized, so the first toggle is quick. Desktops that cannot minimize windows, such as Hyprland, show it instead.

## Choosing the model and permissions

Set these in Mimux's `config.toml`. They apply from the next conversation:

```toml
[ask]
launcher = "claude-alt"
model = "claude-opus-5-5"
permission_mode = "plan"
```

| Key | What it sets |
| -- | -- |
| `launcher` | The program that starts Claude Code: a name on your `PATH` or a path. The default is `claude`. A wrapper that selects another account works too, and the [settings picker](configuration.md#settings-picker) lists the ones it finds |
| `model` | The model, `claude-sonnet-5-5` by default |
| `permission_mode` | A [Claude Code permission mode](https://code.claude.com/docs/en/cli-reference#cli-flags). Leave it out to use your own Claude Code settings |

With `permission_mode = "bypassPermissions"`, Claude Code can run commands and edit files without asking you first.
If a value is invalid, the window names it and starts no new conversation until you correct it.

## Changing the instructions

Ask gives Claude Code a built-in `CLAUDE.md` and settings file, and rewrites both before each conversation. To change them, put your own in `ask-overrides/` beside Mimux's `config.toml`:

- `ask-overrides/CLAUDE.md` replaces the built-in instructions.
- `ask-overrides/settings.json` is merged over the built-in [Claude Code settings](https://code.claude.com/docs/en/settings). List only what you change, and use `null` to remove a setting.

```json
{
  "effortLevel": "high",
  "skillOverrides": { "my-skill": "on" }
}
```

A list replaces the built-in list whole. If you override `hooks.UserPromptSubmit`, repeat `mimux ask context || true` in it, or Ask can no longer tell Claude Code which tab you came from.
Overrides apply from the next conversation. If one cannot be read, Ask names the file and waits for you to fix it.
