# Ask window

The Ask window holds Claude Code conversations about what you are looking at: one for each project you summoned it from, and a plain one.
It is a third window role with its own process, application id `io.github.mimux.Gui.Ask.p<port>`, launcher entry, and log, and takes no `--profile`.
The header shows the conversation name, such as `ask · Mimux`, between GNOME's configured window buttons, which appear as [flat icons](panels.md#glass-light). The close button and Alt+F4 minimize the window and keep its conversations running, just like toggling it. `mimux-gui ask stop` ends the window.
In GNOME, [Mimux Shell](quake.md#mimux-shell) keeps the minimized window out of the dash, the overview, and Alt+Tab, so it has an icon there only while it shows.
The header shows Starting Claude Code… below the conversation's name until the agent reports in through Claude Code's `SessionStart` hook or the [startup timeout](../../crates/mimux-gui/src/ask.rs) expires.
It has no tab row, palette, or Agents sidebar, and Ctrl+Comma toggles its [Appearance panel](configuration.md#appearance-panel); a failed summon or a lost server connection is named over the terminal's bottom left corner, and losing the server shows the [same panel](tabs.md#closing-tabs-and-the-window) as the other windows.
It needs [Claude Code](https://code.claude.com/docs/en/overview) installed on the machine, since each conversation starts it through the launcher that `[ask]` configures below.

`mimux-gui ask toggle` shows and hides it:

- While the Ask window has focus, it minimizes.
- Otherwise it uses the `context` action on the session bus to find the focused session or quake window on that port and the session in its active tab. It shows the project's conversation if the tab belongs to one. A tab outside a project or no focused Mimux window opens the plain conversation. The command raises Ask, starting it if needed.

`mimux-gui ask` raises a running Ask window as it is, and starts one on the plain conversation.
Nothing starts the Ask window at login; the first toggle starts it.
`mimux-gui ask --background` starts Ask minimized without opening a conversation. It initializes the renderer off screen so the first toggle just raises it. The command leaves any running Ask window alone and exits without a recovery window if the server is unreachable. GNOME keeps the window off screen from its first frame. Desktops without minimization, such as Hyprland, show it.
Each conversation runs Claude Code in a session outside every project on this machine, named `ask` for the plain one and `ask-<session>` after a project's main session, with a number added while that name runs, in the Ask home.
[The launch command](../../crates/mimux-models/src/ask.rs) runs the configured launcher there, a program that starts Claude Code and passes its arguments on, such as `claude` or an account's wrapper, which picks the Claude home.
It starts Claude Code with the configured model and names the session after the conversation's label. A project's conversation also mounts the project's directory, whose `CLAUDE.md` loads.
The command starts with a space to stay out of the history of shells that ignore such lines, such as zsh with `HIST_IGNORE_SPACE`. It clears the screen before starting Claude Code so the command itself isn't visible.
The window remembers each conversation's session in `gui/<port>/ask.json` and keeps it while the session runs, so a restarted window, as after `just update`, shows it again.
Claude Code exiting ends the conversation's session. Ask minimizes if that conversation was active. The next summon starts a fresh conversation in a new tab, even if the old terminal hasn't stopped yet.
If the server cannot type the launch command, Ask ends the session it created and shows the error over the terminal. A retry can then reuse the same session name.
Its agent appears in the [Agents panel](agents.md#agents-panel) like any other. You can answer permission prompts in the Ask window or, when Claude Code reports them to Mimux, in the panel's waiting list.

Each summon writes what you viewed to the conversation's context pointer, `gui/<port>/ask/<session name base>.json`: the project, and the session and host of the tab you came from.
The conversation's `UserPromptSubmit` hook, `mimux ask context`, hands it to Claude Code with your next prompt after it changed, and with the first prompt of each new conversation, such as after `/clear`, so "this session" means that tab.

The Ask home, `ask` beside the server's database, is the conversations' working directory and holds the persona as `CLAUDE.md` and [Claude Code settings](https://code.claude.com/docs/en/settings) as `.claude/settings.json`, which register the hook.
Before each conversation starts, `mimux-gui` writes either file that is missing or differs from [its built-in persona and settings](../../crates/mimux-gui/src/ask) with your overrides applied, so an edit made in the Ask home lasts only until the next conversation.

Your overrides are files in `ask-overrides/` beside Mimux's `config.toml`, which is `MIMUX_CONFIG` or [the platform's configuration file](../platform-installation.md#platform-ownership); the window reads them and leaves them as they are:

- `ask-overrides/CLAUDE.md` replaces the built-in persona.
- `ask-overrides/settings.json` holds a JSON object merged over the built-in settings as a [JSON merge patch](https://www.rfc-editor.org/rfc/rfc7386): each member replaces the setting of its name, an object member merges into an object setting, and `null` removes the setting.

A settings override holds only the settings it changes, and the rest stay as Mimux ships them; this one raises the effort and turns on a skill:

```json
{
  "effortLevel": "high",
  "skillOverrides": { "my-skill": "on" }
}
```

A list in the override replaces the built-in list whole, so a `hooks.UserPromptSubmit` list replaces Mimux's context hook and has to repeat `mimux ask context || true` to keep the summon context.
Each override applies from the next conversation, and deleting one brings back the built-in file.
Ask waits for you to fix an unreadable override, such as a symlink with a missing target, or a settings override that is not a JSON object. It names the file or link over the terminal.

The Ask window reads `[ask]` in Mimux's `config.toml` before each new conversation. Changes leave running conversations alone.
When you omit `launcher` or `model`, Ask uses the [built-in defaults](../../crates/mimux-models/src/ask.rs).
The launcher is a program name the conversation's shell finds on `PATH` or a path to one; the [settings picker's](configuration.md#settings-picker) Ask section cycles through the `claude` and `claude-*` programs on `PATH`.

By default, Ask omits `--permission-mode` so Claude Code uses your own permission settings.
Set `permission_mode` to a [Claude Code permission mode](https://code.claude.com/docs/en/cli-reference#cli-flags) to override them for Ask. Even `"default"` explicitly selects a mode. Remove the key to inherit your settings again.
The example starts conversations in plan mode.

```toml
[ask]
launcher = "claude-alt"
model = "claude-opus-5-5"
permission_mode = "plan"
```

With `permission_mode = "bypassPermissions"`, Claude Code can run commands and edit files without asking you first. It may ask you to acknowledge this mode at startup.
If `launcher`, `model` or `permission_mode` is invalid, the window names the setting over the terminal and starts no new conversation until you correct it.

To toggle the Ask window with a key in GNOME, add a custom keybinding in Settings, Keyboard, View and Customize Shortcuts, Custom Shortcuts, whose command is:

```sh
sh -lc 'exec mimux-gui ask toggle'
```

The login shell finds `mimux-gui` on the `PATH` your profile sets, which GNOME's own environment may lack.
On Hyprland, Sway, and KDE Plasma, bind it as [the quake's guide](quake.md#keybindings-on-other-desktops) shows.

The first conversation in a fresh Ask home shows Claude Code's workspace trust dialog with "No, exit" preselected: choose Yes, once on each box, since Enter exits Claude Code, which ends the conversation and minimizes the window.

`just update` stops the quake and Ask windows but leaves the session window running; once the server runs the new build, it starts an Ask window that ran in GNOME again minimized, in that window's desktop session.
A session or quake window from a build older than the `context` action answers no context, so Ask shows the plain conversation for it until that window restarts; the Ask window's log names each window whose context it did not read.
A corrupt `gui/<port>/ask.json` stops the Ask window from starting, as a corrupt `quake.json` stops the quake, and the launch's notification names the file.
Under Wayland, raising a window requires an activation token. GNOME custom shortcuts supply none, so a running Ask window asks [Mimux Shell](quake.md#mimux-shell) to raise it. If the extension is unavailable or too old to handle the request, Ask falls back to the launcher's token. On GNOME, if the extension does not answer at all, Ask shows a notice over the terminal once per launch, as [the quake does](quake.md#without-mimux-shell).
The Ask window's log says whether each raise had a token and names a raise Mimux Shell refused.
The log also names how long each summon took: reading the project and this machine's sessions, starting or reusing the conversation, and showing its tab.
