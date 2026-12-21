# Sync Git checkouts between computers

If you keep the same repository on several computers, Mimux can move commits between them and update a checkout that has fallen behind. Sync is off until you turn it on.

It needs the other computers [listed as SSH hosts](../several-computers.md#open-terminals-on-other-computers) and the checkout at the same path on each. Use it with computers and repositories you trust, since it changes Git settings and can run a repository's hooks.

## Turn it on

For one project, open the [Branches panel](../gui/branches.md) in mimux-gui, choose its **Sync off** button, read the changes it will make and choose **On**. **Off** keeps the project out, and **Server default** follows the setting below.

For every new project on this computer, add this to [Mimux's config.toml](../platform-installation.md#files-and-logs) and restart Mimux:

```toml
[git]
box_sync = true
```

Each computer pulls changes into its own checkout and keeps its own sync choices, so turn it on at both ends for commits to travel both ways.

## What it changes

- It adds a Git remote named after each computer that has the repository, and fetches from it. It clears any separate push URL on that remote.
- It sets `receive.denyCurrentBranch=updateInstead`, which lets a push from another computer update a clean checkout.
- When your branch is behind and the checkout is clean, it copies missing Git LFS files and fast-forwards. A `post-merge` hook in the repository runs as usual.
- Checkouts with uncommitted changes or diverged branches stay as they are.

Mimux logs planned Git setting changes before making them. Turning sync off stops future syncing and leaves the settings in place.

To have branches follow one computer in particular, name it in the `[remote]` table. It must be one of your `hosts`.

```toml
[remote]
name = "desk"
hosts = ["notebook", "build-box"]
upstream = "notebook"
```

## Scheduled fetches

Separately, Mimux fetches `origin` for your active projects about every 30 minutes, so the Branches panel shows current counts. To stop that, set `periodic_fetch = false` under `[git]` and restart Mimux. Opening the panel still fetches.
