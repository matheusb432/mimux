# Mimo, the desktop pet

Mimo is a small pixel-art robot who lives on your Linux desktop and shows what your Claude Code and Codex agents are doing. A widget beside him shows how much of your plan is used.
You notice an agent waiting for you, or one that has finished, without looking at a terminal.

He needs X11 or XWayland, and Mimux's [agent hooks](README.md#connect-claude-code-or-codex) to know what your agents do. He is installed with Mimux's [desktop programs](platform-installation.md#installing).

## Start him

```sh
mimux-pet            # show Mimo, starting him if needed
mimux-pet hide       # hide him until the next show
mimux-pet settings   # open his settings in mimux-gui
mimux-pet restart    # restart him, such as after an update
```

To have him at login, add `mimux-pet show` to your desktop's startup applications.
If every monitor is asleep, he appears when one wakes.

## What he is telling you

| Mimo | Meaning |
| -- | -- |
| A question mark | An agent waits for your answer |
| Dots over his head | An agent is thinking |
| Works at his computer, with notes rising | Agents are working, including subagents |
| Cheers, then wears a green number | That many sessions finished since you last looked |
| Holds an hourglass | An idle Claude Code session is about to lose its prompt cache, the saved context that makes its next turn cheaper. He warns in the last ten minutes, for sessions with more than 120,000 tokens cached for an hour |
| Trails an unplugged cord | He cannot reach the Mimux server |
| Stands idle, or sleeps | Nothing to report |

He follows agents on this computer and on the [other computers](several-computers.md#open-terminals-on-other-computers) Mimux watches.

## Sessions waiting on you

Click Mimo to open the session that needs you in [mimux-gui](gui.md). He picks the one that has waited longest, then a finished one, then one whose cache is running out. With none of those, he opens mimux-gui itself. Clicking a finished session takes it off his count.

Rest the pointer on him while something waits, and a card lists each waiting session with its project and computer. Click a row to open that one. The card never shows what the agent asks.

Drag him to move him, or throw him.

Right-click Mimo or the widget for a menu with the waiting sessions, your usage, and switches for the pet and the widget. **Hide both** hides the two together. Bring them back from mimux-gui's settings, or run `mimux-pet show` for Mimo alone. **Quit Mimo** stops him.

On GNOME with Wayland, clicking the bare desktop may leave the menu open. Click a window, or right-click Mimo again.

## Settings in mimux-gui

**Settings…** in his menu, or `mimux-pet settings`, opens [mimux-gui's settings](gui/configuration.md#settings-picker). Changes in the **Pet** section apply at once and last across restarts:

| Setting | What it changes |
| -- | -- |
| Pet visible, Pet size, Pet look | Whether he shows, his size from 50 to 300 percent, and one of three looks: violet radio bot, mint sprout, or coral owl. Try 200 on a 4K display |
| Floor | Stands him at the bottom of the screen, or on a line you pick |
| Walk | How far he walks: a short range, the whole screen, or a range you pick |
| Recenter pet | Brings him back to the main screen |
| Widget visible, Widget size, Widget look | The usage widget, described below |
| Widget 5-hour window | Adds the 5-hour window beside the weekly one |
| Widget sits | **Free**, where you drop it, or **At feet**, following Mimo |
| Reset widget | Returns the widget to the bottom-right corner of the main screen |

## Usage widget

The widget shows the share of the weekly limit each Claude and Codex account has used, turning pink from 90 percent. **Card** adds a meter and the time until reset, and **Block** shows just the name and percentage.
Click it to open the same session a click on Mimo would, and drag it to move it. Hiding Mimo leaves the widget on screen.

In the settings' **Usage** section, choose for each account:

- **Show**: keep its row, with `—` once the figure is out of date.
- **Hide**: leave it out.
- **Only when current**: show it only while the server has a recent figure.

The [Agents sidebar](gui/agents.md#claude-and-codex-usage) and Mimux in the browser on this computer follow the same choice. If you hide every account, the widget disappears until one can show.
The figures come from the Mimux server. [Claude and Codex usage](gui/agents.md#claude-and-codex-usage) says how it gets them and how to add accounts.

## Troubleshooting

- **He does not start.** The error appears in the terminal, and his log is `$XDG_RUNTIME_DIR/mimux-pet/desk.log`. `desk.log.1` is from the launch before. He needs `XDG_RUNTIME_DIR`, which a normal desktop login sets.
- **He ignores your agents.** Check that `mimux agents install` ran and that you restarted the agents afterwards.
- **A click does nothing.** He looks for `mimux-gui` on your `PATH` and then in `~/.cargo/bin`.
- **The text looks blocky.** Install the Maple Mono font. Without it he uses a simple built-in one.

His position and settings are in `~/.local/state/mimux-pet`. He changes no GNOME settings and has no tray icon.
