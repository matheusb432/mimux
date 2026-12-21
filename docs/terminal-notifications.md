# Notifications

Mimux can notify your phone when an agent asks for permission, asks a question, finishes its turn or fails, as long as nobody has that session open. This needs tmux or herdr-core on the computer.

1. On the computer, run [`mimux agents install`](README.md#connect-claude-code-or-codex) and restart your agents.
2. On the phone, open Mimux from its Home Screen icon, go to **Settings → System** and turn on **Push notifications on this device**.

You get one notification per session until you open it. To silence a project, turn off **Push notifications** in its settings.

## Desk first

On GNOME with [Mimux Shell](gui/quake.md#mimux-shell), Mimux alerts you on the desktop first while you are at the computer. A waiting agent's notification then goes to your phone after about two minutes, unless you open the session or the agent stops waiting. Locking the screen or leaving the computer idle sends it right away.

Other desktops send notifications to the phone right away. So does GNOME when Mimux Shell isn't running.

An agent on another computer follows that computer's desktop. The [hold](../crates/mimux-server/src/terminal_activity/push_gate.rs) and [how presence expires](../crates/mimux-models/src/push_notifications/desk_presence.rs) are defined in the source.

## Notifications from other programs

### In tmux

Mimux also notifies you when a session in tmux does one of these:

- **Rings the bell.** The program prints a BEL character.
- **Asks for a notification.** The program prints an OSC 9 or OSC 777 escape sequence, and the notification shows its text.
- **Finishes a long command.** The command ran for at least 30 seconds and returned to the shell. A script run through a shell counts as the shell, so it raises nothing.

For example, this notifies you when the tests end:

```sh
cargo test; printf '\033]777;notify;cargo;tests finished\007'
```

OSC 9 is `ESC ] 9 ; message BEL` and OSC 777 is `ESC ] 777 ; notify ; title ; body BEL`. Both may end with `ESC \` instead of BEL or arrive wrapped in tmux passthrough. OSC 9 progress reports, such as `9;4`, are not notifications.

### In herdr-core

Programs report their status with OSC 7501. Mimux notifies you when a turn ends as `done`, `blocked` or `error`, or when a program becomes `blocked` or `error` outside a turn. Bells, OSC 9, OSC 777 and long commands raise nothing here.

```sh
printf '\033]7501;state=working:app=build\033\\'; make; printf '\033]7501;state=done:app=build\033\\'
```

Codex reports its status this way by itself. Claude Code does too, unless `CLAUDE_CODE_DISABLE_TERMINAL_TITLE` is set.

## Agents without the hooks

You only need this in tmux, and only if you don't want to run `mimux agents install`.

**Claude Code** picks a notification method by itself only in some terminals. Choose one in `~/.claude/settings.json`:

```json
{
  "preferredNotifChannel": "ghostty"
}
```

It then asks for a notification when it needs permission or has been idle for a while. To hear about the end of each turn as well, add a `Stop` hook:

```json
{
  "hooks": {
    "Stop": [
      {
        "hooks": [
          {
            "type": "command",
            "command": "printf '%s\\n' '{\"terminalSequence\":\"\\u001b]777;notify;Claude Code;Turn complete\\u0007\"}'"
          }
        ]
      }
    ]
  }
}
```

**Codex** notifies when a turn ends or it needs approval, but only while it believes the terminal is out of focus, which it can't tell reliably in tmux. Set both of these in `~/.codex/config.toml`:

```toml
[tui]
notification_method = "osc9"
notification_condition = "always"
```

## Push services

Notifications travel through the push service of the browser you subscribed with, such as Google's for Chrome, Mozilla's for Firefox, or Apple's for Safari and iPhone web apps. Mimux encrypts each one for your device, so the service can't read it.

The service does see a contact it can reach about the notifications. By default that is [the Mimux repository's address](../crates/mimux-infra/src/web_push.rs), which says nothing about you or your computer. To use your own, set a `mailto:` or `https:` address in [Mimux's config.toml](platform-installation.md#files-and-logs) and restart Mimux:

```toml
[push]
vapid_contact = "mailto:push@example.org"
```

An address on `localhost` is refused, and Mimux then logs why and keeps the default. When a push service refuses a notification, the server log has the status and reason it gave, such as Apple's `BadJwtToken`.

[Outbound traffic](outbound-traffic.md) lists what else Mimux sends from your computer.
