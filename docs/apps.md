# Local apps

A local app is a web page served by a program on your computer, such as a review tool or a dashboard you run for yourself. Mimux can open it on your paired phone and in your other browsers, beside your terminals.
The program listens on a Unix socket, a file that programs on one computer use to talk to each other. It never needs to listen on your network.

The examples here use a made-up app called Heron.

## Add an app

1. List it in Mimux's `config.toml`, normally `~/.config/mimux/config.toml` on Linux:

   ```toml
   [[apps]]
   id = "heron"
   name = "Heron"
   socket = "/run/user/1000/heron/web.sock"
   start = ["/home/me/.local/bin/heron", "server", "start"]
   ```

2. Restart the server with `mimux down` and `mimux up`. If you set Mimux up with plain shells instead of tmux or herdr-core, your sessions end when it stops.
3. Run `mimux apps list` to check it.

| Key | What it holds |
| --- | --- |
| `id` | 1 to 32 lowercase letters, digits or hyphens. It names the app in links |
| `name` | The name you see, up to 40 characters |
| `socket` | The absolute path of the app's socket |
| `start` | Optional. The command that starts the app, as a list of up to 16 arguments. The first is an absolute path or a program on Mimux's `PATH`. No shell is involved |

You can list up to 8 apps. If any entry is invalid, the server loads none of them and logs why.
Keep the socket and its folder readable only by you, because anyone who can reach it uses the app as you.
Each computer opens only its own apps, and `mimux data export` leaves them out.

### App states

| `mimux apps list` shows | Meaning |
| --- | --- |
| `ready` | The app answers |
| `stopped` | Nothing answers on its socket. Opening it runs its start command |
| `starting` | Mimux is running its start command |
| `start_failed` | The last start did not bring it up |
| `unreachable` | Connecting failed another way, such as a permission error |

## Open an app

In a project, open the drawer under the tab rail and choose the app after Terminal and Files. It opens for that project. Outside a project, it opens on a screen of its own.

The app keeps its place, and keeps playing audio or video, while you switch to Terminal, Files, or another project. Mimux keeps up to four app pages open and closes the one you looked at least recently.
If the app is not running, Mimux starts it and shows **Starting**. After a dropped network or a restart it retries by itself, and **Retry** tries at once.

## When Mimux starts an app

Mimux runs the start command when you open the app, or when an app page you are looking at reconnects and finds it stopped. It does not start apps in the background.
It tries at most once a minute, in your home folder. On Linux the app then keeps running when Mimux restarts.

The command must return once the app is serving, and succeed if the app already runs. Its output goes to the Mimux service's journal.

## Items that need you

An app can report items that wait for you, such as reviews. Mimux files each one under the project whose folder contains it, or under **Other**.

- Home counts them with your waiting agents, such as "3 agents and 3 reviews need you". Tap an item to open it in the app.
- The [Agents sidebar](gui/agents.md#agents-panel) in mimux-gui lists them too. Clicking one opens it in the app's own window, if the app is running and has one.
- Devices with [push notifications](terminal-notifications.md) on get one for each new item. An item notifies once until you see it. A paused project, or one with notifications off, sends none.

An app that is not running shows no items.

## What an app can see

- App pages run in a sandbox without access to Mimux's cookies or storage.
- Mimux does not pass your cookies, credentials, or Tailscale identity to the app.
- Each opened page uses a private link that works only on the device that opened it. It expires after two hours without use, after a day, or when Mimux restarts, and Mimux then opens a new one. Removing the device from Connections ends its pages at once.

If you are writing an app, [the app contract](agents/apps.md) covers the project folder Mimux passes along, the items list, and the messages a page can exchange with Mimux.
