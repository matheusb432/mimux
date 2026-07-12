---
name: agent-session-tracking
description: Use in mimux when working on the Summary tab's data — tracked agent sessions, `sapp-serve hook` events, the agents.json store, transcript_path, rich vs terminal session modes, a "no transcript for this session" empty state, empty/missing Summary transcripts, or deploying a change to hook behavior.
---

# Agent Session Tracking & Transcripts

## Overview

The Summary tab is a read-only replay of Claude Code's native transcript keyed by zellij session name. Hooks update tracked-session state, application slices resolve what the UI can show, and the server streams transcript content through the hub.

## Data flow

| Stage | Where | What matters |
| -- | -- | -- |
| Hook shell | `~/.claude/settings.json` runs `sapp-serve hook session-start\|stop\|session-end`; `crates/server/src/hook.rs` reads `$ZELLIJ_SESSION_NAME` plus the stdin payload | No `$ZELLIJ_SESSION_NAME` means a silent no-op. Hook commands always exit 0; errors go to stderr only |
| Tracking commands | `crates/application/src/tracking/{record_start,record_stop,record_end,identity}.rs` | These slices own session event handling. Do not bury tracking rules in `crates/server` |
| Tracked store domain + adapter | `crates/domain/src/tracking` plus `crates/infra/src/agents_file.rs` | `agents.json` records status, turns, `session_id`, `title`, and `transcript_path` |
| Claude title registry | `crates/infra/src/claude_registry.rs` | Session titles come from Claude's live registry, not from the transcript |
| Session mode resolution | `crates/domain/src/sessions/mode.rs`, consumed through `ResolveSession` / `GetSessions` in `crates/application/src/sessions` | Rich vs tracked-only mode must flow through the application slices, not ad hoc server checks |
| Transcript probe + adapter | `crates/infra/src/transcript/{probe,claude}.rs` | Rich mode requires both a stored `transcript_path` and a readable transcript file |
| Streaming | `crates/server/src/http/ws.rs`, `crates/server/src/stream/rich.rs`, and `crates/infra/src/hub.rs` | WebSocket dispatch stays in the server shell; transcript replay and fan-out stay on the stream/hub path |

## Diagnosing an empty transcript

"No transcript for this session" on an **active** session means the record's `transcript_path` is null or the file is gone. Check the record first:

```bash
jq '.sessions.<name>' ~/.local/state/sapp-phone-app/agents.json
```

- `transcript_path: null` → the last hook update did not capture a usable transcript path. The next real hook event should heal it; deployment alone rewrites nothing.
- `/clear` (new `session_id`) deliberately wipes `title` + `transcript_path`; the next payload refills them.
- Path set but file missing → transcript probing degrades silently to tracked-only mode.
- The client fetches `/sessions` when the Summary list mounts, so after the store heals the user must revisit the list and re-open the session.

## Deployment surfaces — three artifacts, not one

| What changed | Artifact that must refresh | Command |
| -- | -- | -- |
| Hook behavior | `~/.cargo/bin/sapp-serve` — hooks exec a fresh process per event off PATH | `just install`; effective on the next hook event, no restarts needed |
| Server routes/logic or embedded client wiring | `target/release/sapp-serve` + the running service (`.run/serve.pid`) | `just rebuild-serve` |
| Client (Leptos) assets embedded into the server | generated client dist plus a rebuilt server binary | `just build-client && just build` |

`just install` is the easy step to miss: a hook fix deployed only with `just rebuild-serve` changes nothing for future hook events. Also verify `which -a sapp-serve` resolves to the intended PATH binary.

## Verification recipes

- **Hermetic hook check** (real Claude payload, zero real-state mutation): `XDG_STATE_HOME=<tmp> ZELLIJ_SESSION_NAME=<x> claude -p "ok" --model haiku`, then inspect `<tmp>/sapp-phone-app/agents.json`.
- **Scratch server against copied state**: copy the real store, point `XDG_STATE_HOME` at the copy, run `sapp-serve --port <free> --zellij zellij` (the explicit flag forces the real adapter even in a debug build, since debug builds default to null adapters under the hermetic-mode change), then `curl /sessions` and stream `ws?session=<name>`. Never point test servers at the real state dir.
- **Test suites**: seed a tempdir state root with a `transcript_path`-bearing record and run the binding gate with `just test`.
