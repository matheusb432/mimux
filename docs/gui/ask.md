# Ask window

The Ask window holds Claude Code conversations about what you are looking at: one for each project you summoned it from, and a plain one.
It is a third window role with its own process, application id `io.github.mimux.Gui.Ask.p<port>`, launcher entry, and log, and takes no `--profile`.
It draws its terminal below a header bar naming the conversation it shows, such as `ask · Mimux`, between GNOME's configured window buttons, drawn as [flat icons](panels.md#glass-light); its close button and Alt+F4 minimize it as a toggle does, keeping it and its conversations running, while `mimux-gui ask stop` ends the window.
In GNOME, [Mimux Shell](quake.md#mimux-shell) keeps the minimized window out of the dash, the overview, and Alt+Tab, so it has an icon there only while it shows.
While a conversation the window started has not reported its agent, as Claude Code's `SessionStart` hook does to Mimux, the header says Starting Claude Code… below the conversation's name, for at most [a bound](../../crates/mimux-gui/src/ask.rs).
It has no tab row, palette, or Agents sidebar, and Ctrl+Comma toggles its [Appearance panel](configuration.md#appearance-panel); a failed summon or a lost server connection is named over the terminal's bottom left corner, and losing the server shows the [same panel](tabs.md#closing-tabs-and-the-window) as the other windows.

`mimux-gui ask toggle` shows and hides it:

- While the Ask window has focus, it minimizes.
- Otherwise it reads, through the `context` action each session and quake window publishes on the session bus, which of the port's windows has focus and the session its shown tab shows. When that tab belongs to a project, the Ask window shows the project's conversation; when it does not, or no Mimux window has focus, it shows the plain one. It raises the window, starting the Ask window when none runs.

`mimux-gui ask` raises a running Ask window as it is, and starts one on the plain conversation.
`mimux-gui ask --background` starts one minimized and on no conversation, so it sets up its renderer off screen and the first toggle only raises it; it leaves a running Ask window as it is, and exits without the recovery window while the server does not answer. GNOME keeps such a window off screen from its first frame; desktops without minimizing, such as Hyprland, would show it.

Each conversation runs Claude Code in a session outside every project on this machine, named `ask` for the plain one and `ask-<session>` after a project's main session, with a number added while that name runs, in the Ask home.
[The launch command](../../crates/mimux-models/src/ask.rs) runs the configured launcher there, a program that starts Claude Code and passes its arguments on, such as `claude` or an account's wrapper, which picks the Claude home.
It starts Claude Code without permission prompts, with the configured model and named after the conversation's label; a project's conversation also mounts the project's directory, whose `CLAUDE.md` loads.
The line starts with a space, so shells that ignore such lines, as zsh with `HIST_IGNORE_SPACE` does, keep it out of their history, and clears the screen before Claude Code starts, so the window does not show the typed line.
The window remembers each conversation's session in `gui/<port>/ask.json` and keeps it while the session runs, so a restarted window, as after `just update`, shows it again.
A conversation lasts until Claude Code exits, which ends its session: the window minimizes when it showed that conversation, and the next summon for it starts a fresh one, in a tab of its own even when the ended conversation's terminal had not stopped yet.
A start whose launch line the server could not type ends the session it created, so a retry takes the same name, and says why over the terminal.
Its agent appears in the [Agents panel](agents.md#agents-panel) like any other.

Each summon writes what you viewed to the conversation's context pointer, `gui/<port>/ask/<session name base>.json`: the project, and the session and host of the tab you came from.
The conversation's `UserPromptSubmit` hook, `mimux ask context`, hands it to Claude Code with your next prompt after it changed, and with the first prompt of each new conversation, such as after `/clear`, so "this session" means that tab.

The Ask home, `ask` beside the server's database, is the conversations' working directory and holds the persona as `CLAUDE.md` and Claude Code settings as `.claude/settings.json`, which register the hook.
[The persona and the settings](../../crates/mimux-gui/src/ask) are built into `mimux-gui`, which writes either file that is missing or differs before each conversation starts, so change them in the repository rather than in the Ask home.

`launcher` and `model` under `[ask]` in Mimux's `config.toml` set the conversations' launcher and model, which the Ask window reads before each conversation starts, so a change applies to the next conversation; [`ASK_LAUNCHER_DEFAULT` and `ASK_MODEL_DEFAULT`](../../crates/mimux-models/src/ask.rs) name what it runs without them.
The launcher is a program name the conversation's shell finds on `PATH` or a path to one; the [settings picker's](configuration.md#settings-picker) Ask section cycles through the `claude` and `claude-*` programs on `PATH`.
An invalid `launcher` or `model` starts no conversation until it is corrected, and the window names it over the terminal meanwhile; the conversations already running still show.

```toml
[ask]
launcher = "claude-alt"
model = "claude-opus-5-5"
```

To toggle the Ask window with a key in GNOME, add a custom keybinding in Settings, Keyboard, View and Customize Shortcuts, Custom Shortcuts, whose command is:

```sh
sh -lc 'exec mimux-gui ask toggle'
```

The login shell finds `mimux-gui` on the `PATH` your profile sets, which GNOME's own environment may lack.
On Hyprland, Sway, and KDE Plasma, bind it as [the quake's guide](quake.md#keybindings-on-other-desktops) shows.

The first conversation in a fresh Ask home shows Claude Code's workspace trust dialog with "No, exit" preselected: choose Yes, once on each box, since Enter exits Claude Code, which ends the conversation and minimizes the window.
On an account whose Claude Code settings lack `skipDangerousModePermissionPrompt`, Claude Code may also ask you to acknowledge running without permission prompts.

`just update` stops the quake and Ask windows but leaves the session window running; once the server runs the new build, it starts an Ask window that ran in GNOME again minimized, in that window's desktop session.
A session or quake window from a build older than the `context` action answers no context, so Ask shows the plain conversation for it until that window restarts; the Ask window's log names each window whose context it did not read.
A corrupt `gui/<port>/ask.json` stops the Ask window from starting, as a corrupt `quake.json` stops the quake, and the launch's notification names the file.
Under Wayland, a window raises itself only with an activation token, and GNOME hands a custom keybinding's command none, so a running Ask window asks [Mimux Shell](quake.md#mimux-shell) to raise it, and presents itself with the launcher's token when no extension does, as on other desktops or under an extension older than that request; on GNOME, when Mimux Shell then does not answer at all, it says once a launch, over its terminal, that Mimux Shell is not running, as [the quake does](quake.md#without-mimux-shell).
The Ask window's log says whether each raise had a token and names a raise Mimux Shell refused.
The log also names how long each summon took: reading the project and this machine's sessions, starting or reusing the conversation, and showing its tab.
