# Local apps

A local app is a program on this computer that serves web pages on its own Unix socket. The example below configures a fictional app called Heron.
Mimux opens the apps its configuration names on your paired devices, over its Tailscale HTTPS address, without the app ever listening on a network.

## Configuring an app

List each app as an `[[apps]]` table in Mimux's `config.toml` (`MIMUX_CONFIG`, or `~/.config/mimux/config.toml` on Linux), then restart the server:

```toml
[[apps]]
id = "heron"
name = "Heron"
socket = "/run/user/1000/heron/web.sock"
start = ["/home/me/.local/bin/heron", "server", "start"]
```

| Key | What it holds |
| --- | --- |
| `id` | 1 to 32 lowercase letters, digits or hyphens, unique among the apps; it names the app in links |
| `name` | 1 to 40 characters, shown to you |
| `socket` | The absolute path of the app's socket |
| `start` | Optional: the command that starts the app, as a list of 1 to 16 arguments, the first an absolute path or a program name on Mimux's `PATH`; it never runs through a shell |

[The configuration reader](../crates/mimux-infra/src/apps.rs) rejects more than 8 apps, unknown keys, a repeated `id` and invalid values; then the server serves no apps and logs why.
Each computer serves only its own apps, so `mimux data export` omits `apps` and `mimux data import` keeps the receiving computer's.

Restrict the socket and its parent directory to your user. Requests to the socket run under your account.

## Checking an app

```sh
mimux apps list
mimux apps list --json
```

Each app shows as `ready` when it answers on its socket, `stopped` when no socket answers there, `starting` while Mimux runs its start command, `start_failed` when the last start did not bring it up, or `unreachable` when connecting fails another way, such as a permission error or a socket another user's program serves.
Listing never starts an app.

## Opening an app

In a project's workspace, the drawer under the tab rail lists apps after Terminal and Files. Choose an app to open it for that project. The project tab shows the app's icon while the app is visible.
The app stays open and keeps its place and playback when you switch to Terminal, Files, or another project, so you can switch back immediately. Mimux keeps up to four app pages open and closes the least recently viewed page when it needs room.
Without a project, an app opens on its own screen, with Back to leave it.
If the app was not running, Mimux shows Starting with its start command until it serves; a reload, or reopening the installed app, returns to where the app's page last said it was.
If an app cannot open because it is restarting, the network dropped, or another temporary error occurred, Mimux retries while the page is visible. It retries immediately when you return to the page, the network comes back, or you select Retry.
Mimux tells each open app page whether you are looking at it, so the app can pause what you cannot see while you are in Terminal, Files, another project or another app, or the phone is locked.

## What Mimux runs, and when

Mimux runs an app's `start` command only when you open the app, or an app page you are looking at tries opening again by itself, and its socket is missing or refuses connections; it never starts one in the background, not even to read the items Details shows.
It runs at most one start per app at a time and at most one a minute, in your home directory with Mimux's own environment, and on Linux in its own systemd user scope, so the app keeps running when Mimux restarts.
The command must return once the app serves, and succeed when the app already runs; Mimux then waits briefly for the socket to answer.
Its output goes to Mimux's standard error, which the service's journal keeps.

## What reaches the app

Each opened app gets a private link that works only on the device that opened it, at the address it used, and expires after two hours with no request open or made, or after a day, or when Mimux restarts; revoking the device in Connections ends its app pages at once.
An app that tells Mimux its link expired opens again where it was under a new link.
Pages run sandboxed, with no access to Mimux's cookies or storage.
Mimux forwards only the request headers an app needs to serve pages, media ranges and event streams, and never forwards cookies, credentials, the referring page, forwarding or Tailscale identity headers.
When you open an app from a project, Mimux tells it the project's folder in a `Mimux-Project-Path` header, so the app can show what belongs to that project.

## What the app reports

While Mimux runs, it reads each app's list of items on its socket, such as Heron reviews waiting for you, along with the app's icon.
Each item with a folder goes under the project with the nearest enclosing folder, or under Other; an app that is not running shows no items until Mimux reaches it again.

Home's Details row says what needs you, such as "3 agents and 3 reviews need you", using the nouns the app counts its items with, and the Home button's dot lights while an item needs you.
Details lists each project with its agents and its apps' items, the project that needs you most first and open; tapping an item opens it in its project's tab for that app, and an item under Other opens on the app's own screen.
Each app's mark in Details' header opens everything the app lists, with a count of its items that need you.

When an item starts needing you, or reports a newer time for when it started needing you, Mimux sends a push notification to the devices that turned notifications on in System settings, as it does for terminal sessions.
The notification names the app, the item and its detail, and tapping it opens the item in its project's first tab for that app, or on the app's own screen for an item under Other.
Each item notifies once until you see it: showing the app on any device, or clicking the item in the native terminal's Agents sidebar, lets it notify again, and while a device shows the app its items stay quiet.
An item under a paused project, or under a project whose push notifications are off, sends none; an item under Other follows the device's setting.
Restarting Mimux does not repeat notifications for items that were already waiting.

On this computer, the native terminal's [Agents sidebar](gui/agents.md#agents-panel) lists the items that need you beside the agents waiting on you, and its Agents button counts them.
Clicking one asks the app to show it in the app's own window, raising the window or opening it, for an app that has one; Mimux never starts the app for it.
