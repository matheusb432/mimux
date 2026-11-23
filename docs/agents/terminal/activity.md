# Activity and quick-read

[The activity monitor](../../../crates/mimux-server/src/terminal_activity.rs) owns subscriptions and tmux monitoring.
Attention versions advance only for a bell outside escape strings, an OSC 9 or OSC 777 `notify` request, or a sufficiently long non-shell command returning to its shell or closing.
Title terminators, numeric OSC progress commands, and ordinary output do not request attention.
[Output observation](../../../crates/mimux-infra/src/tmux/output.rs) handles control-mode bytes and tmux passthrough; [foreground tracking](../../../crates/mimux-server/src/terminal_activity/attention.rs) uses periodic pane scans.
A failed tmux listing means no sessions only when [the default server socket](../../../crates/mimux-infra/src/tmux/server_socket.rs) has no server; other failures leave activity unavailable.
Operational status and the session picker propagate inspection failures instead of reporting an empty session list.
Each scan also reports the title of the pane each session displays, ignoring tmux's host-name default; [activity inspection](../../../crates/mimux-application/src/terminal/inspect_terminal_activity.rs) names an untitled pane after its foreground process.
Scans also name the tool in front of that pane, pwf or gtl, which [`TerminalTool`](../../../crates/mimux-models/src/terminal_activity.rs) recognizes from the foreground process name; the browser shows [that tool's controls](browser-controls.md#tool-companions) while it is in front.
Activity frames carry these titles and tools, the tool in [each session entry's](../../../crates/mimux-wire/proto/mimux/v1/terminal_activity_stream.proto) `tool` field. After its first snapshot, a client whose subscription accepts changes receives only the sessions that changed, which [`decode_following`](../../../crates/mimux-wire/src/terminal_activity.rs) applies; [each subscriber's frames](../../../crates/mimux-server/src/webtransport/activity/subscriber_frames.rs) hold back title-only changes of sessions it does not show for a few seconds, unless another change carries them sooner.
An observed pane that sets its title triggers a rescan at the next publish instead of waiting for the periodic scan.
The tmux and herdr-core lifecycles supply activity monitoring and push.
On herdr-core, [one `hc events` stream](../../../crates/mimux-infra/src/herdr_core/activity.rs) keeps [a view](../../../crates/mimux-infra/src/herdr_core/events.rs) of this machine's sessions, one pane each, which scans read without running `hc`; each session's observer follows its titles, its end, and the attention [its program's OSC 7501 status](../../../crates/mimux-models/src/terminal_activity/program_status.rs) raises, and the stream's `missed` and reconnect snapshots raise what changed meanwhile.
Its observers count every attention themselves, so herdr-core sessions add no long commands or agent hooks' attention, and bells and OSC 9/777 requests raise none.
[Terminal notifications](../../terminal-notifications.md) describes sender configuration.

Clients name sessions on configured hosts in [the activity stream's](../../../crates/mimux-wire/proto/mimux/v1/terminal_activity_stream.proto) remote fields, so peers that predate them exchange only this machine's sessions.
[The host monitor](../../../crates/mimux-server/src/remote_hosts.rs) scans each host in its own task with one [`mimux terminal panes --json` there](../../../crates/mimux-infra/src/ssh/listing.rs), whose panes give both the host's session listing and its sessions' activity, whichever lifecycle the host runs. It scans periodically only while a client follows the listings or [remote activity](../../../crates/mimux-server/src/terminal_activity/remote_hosts.rs) follows a subscribed session on the host, and once per explicit refresh otherwise; it backs off while scans fail and rescans a host soon after an observed title change. Remote activity uses the scans of subscribed hosts whose latest listing succeeded.
Snapshots report the subscribed sessions that their host's latest successful scan lists, with titles and attention like this machine's, while this machine's scan succeeds.
[Each host's stream](../../../crates/mimux-server/src/terminal_activity/host_feed.rs) follows its subscribed sessions through [one `ssh <host> mimux terminal activity watch`](../../../crates/mimux-infra/src/ssh/activity_watch.rs), which [relays](../../../crates/mimux-cli/src/terminal/activity.rs) that host's own activity frames for those sessions alone, asked for through `subscribed_sessions_only` and the session this machine shows, compressed with one stream-wide DEFLATE history.
Their workers take each new host revision as attention without counting long commands or agents themselves, and the sessions' titles come from the stream rather than rescans.
While the stream cannot start, because the host's Mimux predates it or its server is not running, the workers retry with backoff and observe nothing until it runs; scans share a connection the user's SSH configuration keeps.
Push delivery covers this machine's sessions.

[Browser activity](../../../crates/mimux-browser/src/views/terminal/terminal_activity.rs) tracks viewed sessions.
[Shared notice decisions](../../../crates/mimux-models/src/terminal_activity/notices.rs) baseline initial observations and generation changes rather than treating them as new attention.

[Push targets](../../../crates/mimux-application/src/push_notifications/list_push_targets.rs) require a registered device subscription and exclude paused projects.
Project settings can follow the device, enable, or disable delivery; the monitor reloads targets after committed project and subscription changes, including with no connected client.
[The push gate](../../../crates/mimux-server/src/terminal_activity/push_gate.rs) admits one push per session per unviewed stretch; viewing from any client clears outstanding attention and suppresses delivery.
[Delivery](../../../crates/mimux-application/src/push_notifications.rs) and [the adapter](../../../crates/mimux-infra/src/web_push.rs) use the server's VAPID key and forget dead subscriptions on 404 or 410; apps' items push through the same delivery, as [Apps](../apps.md#item-pushes) describes.
Push payloads carry project/session identity and attention text; browser activity frames carry versions only.
[Device registration](../../../crates/mimux-browser/src/views/settings/push_device.rs) and [the service worker](../../../crates/mimux-browser/pwa/sw.js) own subscription and nondeclarative browser delivery.

[Quick-read decoding](../../../crates/mimux-wire/src/terminal/quick_read.rs) owns incremental VT parsing and bounded candidate batches without I/O or runtime dependencies.
[Quick-read operations](../../../crates/mimux-application/src/terminal/quick_read.rs) resolve and retain file candidates per logical session; [the worker](../../../crates/mimux-server/src/recent_files.rs) owns scheduling and delivery.
Detection uses terminal bytes for every lifecycle.
Relative paths need the current pane or shell directory; absolute and home-relative paths need no directory lookup.
Coalesce a bounded batch of distinct candidates and perform at most one directory lookup per batch, with none while idle.

[ProjectQuickReadPolicy](../../../crates/mimux-models/src/project/quick_read.rs) owns modes, extension matching, and defaults independently of profiles and Files filters.
Resolve it from committed project state on terminal open and catalog changes.
Keep database reads off PTY ingestion, filter before directory/filesystem lookups, and prune disallowed history when policy changes.
Recording rechecks the shared policy so in-flight work cannot restore excluded paths.
[Quick-read UI](../../../crates/mimux-browser/src/views/terminal/ui/terminal_quick_read.rs) uses [shared Files reads](../files.md).
[Terminal path resolution](../../../crates/mimux-application/src/terminal/resolve_terminal_path.rs) takes a row's cells and a cell, picks the [token under it](../../../crates/mimux-models/src/terminal/path_token.rs) with quick-read's delimiters, and resolves it on the session's machine, relative paths from the directory of the tmux pane drawn at that cell; files must pass the session's policy and folders resolve unless the project disables quick-read.
A relative token naming nothing in that directory, such as a file an agent names without its folder, resolves to the file beneath it whose path ends with the token, when the token's last name has [an extension with a letter](../../../crates/mimux-models/src/terminal/path_token.rs).
[The file-name index](../../../crates/mimux-models/src/files/file_name_index.rs) ranks the files that still exist: one changed in the Git work tree or untracked beside tracked files, then one Git tracks, then one a walk found, then the one fewer folders down; files tied for first resolve nothing.
[The listing](../../../crates/mimux-infra/src/fs/file_listing.rs) asks Git for the tracked and untracked files, so untracked build output cannot crowd tracked files out, and walks the folders Git reports wholly untracked, or the whole directory outside a work tree, breadth-first and without hidden entries.
[The kept indexes](../../../crates/mimux-infra/src/fs/file_name_indexes.rs) hold the last directories' listings, and [the operation](../../../crates/mimux-application/src/terminal/resolve_terminal_path.rs) owns the listing bounds and when a name lists its directory again.
A configured host's own Mimux resolves its sessions' paths through [the relay](../files.md#browsing-and-uploads).
mimux-gui ignores recent-file snapshots and offers paths through resolution instead: [its path hover](../../../crates/mimux-gui/src/path_hover.rs) reads the pointer's row from the shown frame, asks once per token while Ctrl is held, and opens only a confirmed token still under the pointer, which [the window's hover](../../../crates/mimux-gui/src/terminal_path_hover.rs) marks and keeps from the terminal in each window whose [capabilities](../../../crates/mimux-gui/src/window_capabilities.rs) offer path peeks.
The phone resolves the token under a hold that starts a [touch selection](browser-controls.md#touch-selection) and opens a confirmed path on the session's machine: files in the [shared viewer](../files.md#text-previews), folders as a tree whose subfolders list when expanded and whose files open in the viewer over it.
[mimux-gui's file viewer](../../../crates/mimux-gui/src/file_viewer.rs) owns what [the card](../../../crates/mimux-gui/src/file_viewer_card.rs) shows, a file or [a folder's tree](../../../crates/mimux-gui/src/folder_tree.rs), and retires reads and listings once another path, file, or tab replaces theirs or the card closes; [session files](../../../crates/mimux-gui/src/session_files.rs) resolve, read, and list on the session's machine, and copy another host's file here for Open in app.
