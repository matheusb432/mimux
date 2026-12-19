# Launch, logs, and launcher entries

## Launch

`mimux-gui --help` lists its commands and options: the session window by default, `open`, `pending`, `settings`, `status`, `stop`, and the `quake` and `ask` windows.

The session, quake, and Ask windows need a local server running tmux or herdr-core and a profile. The quake and Ask use a profile for their appearance editor.
If the server answers but needs [setup](#finish-setup), the window guides you through it. An unknown `--profile` still reports a launch error.
The window connects to the [local socket](../agents/backend.md#local-socket) of the instance its port names, as CLI commands do.
When no server answers on that socket, the session and Ask windows open a recovery window holding the lost-server panel with Retry now, Start server, and the error behind Details. It retries and opens the workspace once the server answers, keeping the requested session or Settings tab.
The quake shows the panel and offers a [local shell](quake.md#without-a-server) in its own window until the server answers. It also does this if the server stops responding after launch, for example during a restart.
If the server refuses the quake on a later attempt, the header reads Server refused the window. The panel explains why and puts the error behind Details. The quake retries only when you choose Retry now or Start server. Local shell stays available.
The GUI and CLI both use [local server discovery](../../crates/mimux-client/src/local_server.rs) to find the configuration and database and select a port.

GTK draws the window with desktop OpenGL by default. Before GTK starts, [the window](../../crates/mimux-gui/src/gdk_environment.rs) disables OpenGL ES and, unless `GSK_RENDERER` names a renderer, Vulkan.
The terminal renders on its own thread and in its own OpenGL context, on the same GPU as GTK. It passes GTK frames as DMABUFs, which GTK can display without copying. If the driver or GTK cannot share those buffers, the terminal reads the frames back into memory and logs the fallback once.
While the terminal's background is opaque, its DMABUFs reach GTK [without an alpha channel](../../crates/mimux-gui/src/render_thread/exchange.rs), so GTK draws them into the window without blending them over what lies beneath.

With [software rendering](configuration.md#software-rendering), GTK draws with Cairo. The terminal uses Mesa’s software OpenGL independently of the display driver and hands GTK frames in memory, overriding `GSK_RENDERER` and `MIMUX_GUI_FRAME_HANDOFF`.
Local shells, the Settings picker and programs that open Ctrl+clicked terminal links start without `GDK_DEBUG`, `GDK_DISABLE`, `GSK_RENDERER` or the software rendering switch. They keep the caller’s original OpenGL driver and frame handoff variables.
A terminal without an OpenGL context or a working renderer shows the error in its place, and the [log](#logs-settings-and-launcher-entries) records it.

Each port, chosen as `--help` describes, has one window.
Launching again raises the existing window instead of opening another, forwarding the launcher's activation token, so the shell lets the window take focus.
`--profile NAME` also accepts a profile id; launching again with it switches the running window.

`mimux-gui open SESSION` shows the session named `SESSION` on this machine, or with `--host HOST` on that configured host, in the port's session window, as clicking an [Agents panel](agents.md#agents-panel) row does, including how it reports a session it cannot open.
A running session outside every project goes to the port's [quake window](quake.md#quake-window) instead, before the session window starts or raises, unless the server does not say where the session belongs [in time](../../crates/mimux-gui/src/open_route.rs), when the session window opens it as its Agents panel would.
It raises a running window as launching again does; without one, it starts the window as `mimux-gui` does, which shows the session once it has restored its saved tabs, and keeps running as that window.
It takes no `--profile`; [the launch](../../crates/mimux-gui/src/application.rs) forwards the session to the running window.
`mimux-gui quake open SESSION` does the same for the port's [quake window](quake.md#quake-window) and adds the session to the quake's tab list.

`mimux-gui pending` opens the next pending session as `open` does, starting with the first when the focused tab has no pending agent. It reads the server even when neither window is open. With no pending sessions it leaves the desktop as it was.
`mimux-gui quake inbox` brings up the quake and opens its [needs-you inbox](quake.md#needs-you-inbox) when there is something to show.

`mimux-gui status` also prints the window's process id, `mimux-gui stop` succeeds when no window runs, and neither opens a display.
`mimux-gui quake`, `mimux-gui quake status`, and `mimux-gui quake stop` do the same for the port's [quake window](quake.md#quake-window), and `mimux-gui ask`, `mimux-gui ask status`, and `mimux-gui ask stop` for its [Ask window](ask.md#ask-window).

## Finish setup

Open `mimux-gui` to finish setup. The panel shows the steps your server still needs. A background launch skips the window if setup is pending.

1. If the server runs direct shells, choose **Use tmux** or **Use herdr-core**. Install the corresponding program (`tmux` or `hc`) first. The choice applies to the whole server. With tmux, Mimux sees your existing tmux sessions and its sessions appear in `tmux ls`.
2. If a choice is saved but the server still runs direct shells, save your work before choosing **Restart server**. Restarting ends direct shells and disconnects clients. If you started the server outside the Mimux user service, restart it yourself and choose **Check again**.
3. If there is no active profile, choose **Create profile**. Mimux activates the first existing profile or creates **Default** with your active projects. You can [edit the profile](catalog-editor.md) later.

The window continues the original launch when the server is ready. **Check again** also picks up setup completed elsewhere. Closing the panel cancels the launch and keeps any choices already saved.

## Logs, settings, and launcher entries

After startup, the window writes its output, including GTK diagnostics and the warnings its code and libraries trace, to `gui/<port>/main.log` beside the Mimux configuration, the quake window to `gui/<port>/quake.log`, and the Ask window to `gui/<port>/ask.log`.
`MIMUX_LOG`, in the filter syntax the server reads it in, selects more, such as `mimux_gui=info`, which logs each terminal attachment's steps with their durations and each change in whether the window shows; an attachment that is [slow to bring output](../../crates/mimux-gui/src/tab_terminal/attachment_timing.rs) logs its steps as a warning without it.
When the window first draws a session's output, it logs the time in milliseconds from process start to each milestone, including GTK startup, reading sessions, loading the terminal configuration, mapping the window, starting the renderer, attaching the terminal, and drawing that frame. It also reports how long configuration loading, shader translation during GTK startup and configuration loading, shader compilation, and renderer startup took. A [slow first frame](../../crates/mimux-gui/src/launch_timing.rs) logs at warning level, which the default filter keeps.
The session window saves its profile in `gui/<port>/desktop.json`. It saves the Agents sidebar's visibility and width, pinned sessions, Closed list visibility, and Branches panel visibility in `gui/<port>/window.json`. The quake saves its sessions, the last visible session, the session it started for each startup project, and its profile in `gui/<port>/quake.json`. On read, it ignores unknown fields and treats missing fields as empty.
The Ask window keeps its conversations' sessions in `gui/<port>/ask.json` and their context pointers in `gui/<port>/ask/`, and the [task picker](task-picker.md#task-picker) its last options and recent values in `gui/<port>/task_picker.json`.
Each launch keeps the previous launch's log as `main.log.1`, `quake.log.1`, or `ask.log.1`.
Each Ask summon also appends its timings, as [a tab-separated row](../../crates/mimux-gui/src/ask.rs), to `gui/<port>/ask-summons.tsv`, which launches keep, so summons across days of use can be read back.
A window launched without a terminal, as the application launcher, [Mimux Shell](quake.md#mimux-shell), and a keybinding launch it, shows a desktop notification with the error that stopped it from starting.

The first launch registers the window with the application launcher under `$XDG_DATA_HOME/applications`, using the window's application id as the entry name, so GNOME Shell shows the role's logo and tracks the window as one pinnable app.
The session window, quake, and Ask window each install a [distinct logo](../../crates/mimux-gui/src/launcher_entry/) beside their launcher entries so you can tell them apart in Alt+Tab and the overview. The PWA uses a [separate icon](../../crates/mimux-browser/src/app/assets/app-icon.svg).
The session window also registers the quake's entry, so [Mimux Shell](quake.md#mimux-shell) can launch the quake before it ever ran; the quake's and the Ask window's entries stay out of application menus.
The entry runs the launching executable with the same Mimux configuration and port.
A changed entry is rewritten only after the window closes: GNOME Shell keeps an open window bound to the entry it loaded, and a rewrite would separate the window from its pinned launcher.
See the [window roles](../../crates/mimux-gui/src/window_role.rs) for application IDs, launcher entry names, and log names, and the [desktop entry encoder](../../crates/mimux-wire/src/desktop_entry.rs) for the entry format.
