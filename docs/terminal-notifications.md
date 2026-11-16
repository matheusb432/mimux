# Terminal notifications

Mimux marks a tmux session as needing attention for three signals. When nobody is viewing that session, it also sends a push notification to subscribed devices. Devices subscribe from System settings, and each project can turn pushes off in its settings.

- A bell: a BEL character outside any escape sequence. The BEL that ends a title update does not count.
- A notification request: OSC 9 (`ESC ] 9 ; message BEL`) or OSC 777 (`ESC ] 777 ; notify ; title ; body BEL`). Either may end with `ESC \` instead of BEL or arrive wrapped in tmux passthrough. The push shows the requested text. OSC 9 sequences that start with a numeric subcommand, such as `9;4` progress reports, are not notifications.
- A long command finishing: a pane's foreground command ran for at least 30 seconds and the pane returned to its shell or closed. Mimux identifies commands by process name, so a script run through a shell interpreter looks like the shell and raises no notice.

Other output never raises a notice. Mimux has no integration specific to any program, so anything that can print these sequences can use them:

```sh
cargo test; printf '\033]777;notify;cargo;tests finished\007'
```

Direct shell sessions raise no notices.

## herdr-core sessions

On the herdr-core lifecycle, only a program's own status reports through OSC 7501, herdr's Program Status Protocol, raise a notice: a turn that ends `done`, `blocked` (asking permission, a question, or a sign-in), or `error`, and a `blocked` or `error` status reached outside a turn. A turn interrupted back to `idle` raises nothing. Bells, OSC 9 and OSC 777 requests, and long commands raise no notice there.

Codex reports this status on its own. Claude Code reports it only while it owns its terminal title, so `CLAUDE_CODE_DISABLE_TERMINAL_TITLE` turns its reports off.

```sh
printf '\033]7501;state=working:app=build\033\\'; make; printf '\033]7501;state=done:app=build\033\\'
```

## Claude Code

Claude Code requests a notification when it needs permission and when its prompt has been idle for a while. Its automatic channel only selects a method in Apple Terminal, iTerm2, kitty, and Ghostty, so choose one in `~/.claude/settings.json`:

```json
{
  "preferredNotifChannel": "ghostty"
}
```

`ghostty` sends OSC 777 with a title and body, and `iterm2` sends OSC 9. For a notice as soon as a turn ends, add a `Stop` hook that returns a `terminalSequence`, which Claude Code writes to the terminal:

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

## Codex

Codex notifies when a turn completes and when it requests approval. By default it only notifies while it believes the terminal is unfocused, which it cannot tell reliably through tmux, and it sends a bare BEL there. Set both in `~/.codex/config.toml` to send the message text regardless of focus:

```toml
[tui]
notification_method = "osc9"
notification_condition = "always"
```

Mimux already suppresses notices for the session you are viewing.
