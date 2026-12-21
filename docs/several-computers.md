# Use several computers

Mimux can connect your computers in two ways. They work separately or together.

- **[Open terminals on other computers](#open-terminals-on-other-computers).** Mimux reaches them over SSH, so their sessions appear beside the ones on this computer.
- **[Share one workspace](#share-one-workspace).** Each computer has the same projects, tabs, layouts and paired phones, and the phone app moves to another computer when one is off.

To keep Git checkouts up to date between computers, see [syncing checkouts](git/syncing-checkouts.md).

## Open terminals on other computers

You need Mimux running on each computer and an SSH alias that connects without asking for a password.

1. On each computer, name it after the SSH alias the others use for it: `mimux setup --name notebook`, then `mimux up`.
2. On this computer, list the others in [Mimux's config.toml](platform-installation.md#files-and-logs), then restart Mimux.

   ```toml
   [remote]
   name = "desk"
   hosts = ["notebook", "build-box"]
   ```

3. Open **Settings → Connections → Remote SSH hosts** on the phone, or **Hosts** in the palette of [mimux-gui](gui/palette.md), and check that they are available.

If a computer reports a name other than its alias, Mimux refuses it and shows why. If the list has a mistake, Mimux ignores it and logs the reason.

### Start a session there

A project's session list ends with a button for the other computers. With several available, it opens a menu. The project must exist on that computer too, with the same ID and its folder in place, and `mimux` must be on the `PATH` SSH commands get.

A tab for another computer shows that computer's initial. The outline is solid while the computer answers and dashed while it is away. A tab stays open after its session ends until you close it, and opening it again restarts the session.

### What works over SSH

- Terminals, with either tmux or herdr-core on the other computer.
- Opening files whose paths appear in the terminal. From mimux-gui you can also upload files to that computer.
- Seeing and answering agents, if you ran [`mimux agents install`](README.md#connect-claude-code-or-codex) there.

Recent files and phone uploads cover only the computer the app is using. [Notifications](terminal-notifications.md) come from the computer you installed the app from, for sessions running on it.

## Share one workspace

Computers that list each other under `[remote] hosts` can share projects, profiles, saved tabs, terminal layouts and paired devices. Each keeps its own active profile, terminal program, start at login, and push notifications.

**Joining replaces the other computer's workspace with this one.** Run it from the computer whose workspace you want to keep, and look at the dry run first. It lists what the other computer would lose.

```sh
mimux workspace join notebook --dry-run
mimux workspace join notebook
```

Paired devices are the exception. Both computers keep all of them, so a phone paired with either works with both. Mimux backs up both databases before changing anything, into a `backups` folder beside each.

After that, edits reach the other computers within seconds, or when they come back online. If two computers change the same thing while apart, the later change wins. To add a third computer, join it from one that already shares the workspace.

`mimux workspace status` shows how each computer is doing and which changes are waiting. A change can wait because a project name conflicts, a clock is minutes off, or the other computer runs a newer Mimux.

### Stop sharing

`mimux workspace leave notebook` stops sharing on this computer and keeps its workspace as it is.

While computers share a workspace, `mimux data import` would replace it on all of them, so it asks for `--force`.

### Undo a join

Do this on **both** computers before starting Mimux on either. Restoring only one leaves the two workspaces drifting apart.

1. Run `mimux down`. `fuser mimux.db` shows whether anything still has the [database](platform-installation.md#files-and-logs) open.
2. Delete `mimux.db-wal` and `mimux.db-shm` beside it, so the old changes aren't replayed onto the backup.
3. Copy the backup from `backups` over `mimux.db`.

## Use the app with several computers

Pair the phone with one computer over [Tailscale](tailscale-access.md) and share the workspace. The app learns the other computers' addresses, and that one pairing works with all of them. Each computer needs Tailscale access and its [terminal port](connection-troubleshooting.md#the-app-opens-but-terminals-stay-empty) reachable.

**Settings → Connections → Computers** shows which computers answer. Choose **Use this computer** to switch.

### When a computer is off

The app opens with what it last saved and looks for a computer that answers. If the one you were using stops answering, the app moves to another and says so, for example "desk went to sleep at 20:22 (idle), using notebook". It stays there until that one stops answering or you switch back.

The round mark in the app bar shows the state of your connections. Tap it for details, **Retry** and **Connections**.

Tabs on a computer that is asleep or off leave the tab row. A dashed outline with the computer's initial and the number of tabs takes their place. Tap it to see how long the computer has been away, [wake it](waking-computers.md#wake-a-computer) or open the project on another computer. The tabs return when the computer answers.

Notifications still come only from the computer you installed the app from, so they stop while it is off.

### Update the app

When the computer you are using runs a newer Mimux than the app, the status mark offers **Update app**. If the computer is the older one, it names the computer to update. Development builds may not say which is newer.

**Update app** runs code from that computer with the app's credential. Share a workspace only with computers you trust to do that.
