# Terminal streams and rendering

## Stream and resume contracts

Use [server instructions](../../../crates/mimux-server/AGENTS.md) for cancellation, bounded work, and teardown.
[Stream limits](../../../crates/mimux-server/src/stream/limits.rs), [transport limits](../../../crates/mimux-transport/src/limits.rs), and wire types own capacities and timings.

A slow peer backpressures the PTY instead of ending the stream; resume acknowledgements take priority over queued output.
Detached direct shells keep draining their PTY.
An attachment that falls behind its bounded queue ends without `Ended`, and reconnect replays detached output.
A session on another host streams through [a relay](../../../crates/mimux-server/src/remote_hosts/terminal_relay.rs): [`ssh <host> mimux terminal relay`](../../../crates/mimux-infra/src/ssh/terminal_relay.rs) passes [that host's own terminal stream](../../../crates/mimux-cli/src/terminal/relay.rs) frames as length-prefixed frames, so the host's server attaches it under its own lifecycle, applies its visibility, and reports the terminal it shows.
The relay waits for the host's hello before a fresh handshake; when the host answers but its relay fails or rejects the session, the stream leaves the existing terminal contents visible and closes without a handshake or `Ended` so clients retry.
It announces `Ended` only when the host's stream does, and ends without it when the relay or the host's server is lost, so clients reattach.
Unknown hosts and confirmed missing sessions receive a terminal rejection, and so does a host the server's listing holds as unreachable, decided from its snapshot before the host's lock and without `ssh`, and a relay whose `ssh` reached no host or whose host sent no hello, which also records the host as unreachable; their rejection, `HostUnavailable`, names the host, the diagnostic, and its contact history.
Terminal and subscription frames use reliable streams; terminal bytes require ordered delivery, and a resume probe must test their stream.
Terminal streams compress server frames with one history per stream; clients keep a separate decoder for each stream.
A terminal hello may carry [an output cadence](../../../crates/mimux-models/src/terminal/output_cadence.rs), which the PWA sends while this device's network saving setting is on; the server takes the supported interval nearest the one asked for, and without one, as from mimux-gui and older clients, output goes out as it is read.
A hello may also name [the fingerprint](../../../crates/mimux-wire/src/terminal/protobuf.rs) of the recent files the client holds for the session; when it matches the session's list, the stream leaves out its first list and later updates prepend to the client's.
Under a cadence, [the output task](../../../crates/mimux-server/src/stream/output.rs) writes output at once when the peer sent input within [the echo window](../../../crates/mimux-server/src/stream/output/pacing.rs) or the cadence's interval has passed since the last output frame, and otherwise holds it until that interval has passed, coalescing it into one frame up to the frame bound; control frames do not wait for held output.
A relayed session's cadence applies on the server the client connects to, which relays the host's frames without one.
QUIC keep-alive and idle timeout detect vanished peers; a lost connection ends its streams without application heartbeats.

A [`mimux-gui` tab terminal](../../../crates/mimux-gui/src/tab_terminal.rs) starts its engine with the configuration's [terminal defaults](../../../crates/mimux-gui/src/terminal_cells.rs), applies new defaults and input settings when the configuration reloads, reattaches after any loss without `Ended`, resets its engine to those defaults for a fresh stream, and discards input typed while disconnected.
A tab on another host detaches once hidden past [the pause policy's](../../../crates/mimux-transport/src/pause.rs) tab grace period, and [its reattachment gate](../../../crates/mimux-gui/src/tab_terminal/reattachment.rs) holds any reattachment until the tab is shown and the remote host stream, which [the server link](../../../crates/mimux-gui/src/server_link.rs) shares with every tab, no longer reports the host unreachable; once that stream reports the host answering again, or answering after the server's refusal of the tab, the tab attaches without waiting out its backoff, which starts again from its shortest delay. This machine's tabs keep their streams while hidden.
[Each window role](../../../crates/mimux-gui/src/window_role.rs) picks whether its hidden tabs on other hosts detach through the connector it gives its tabs: the quake's stay attached, and reattach while hidden after a loss, so summoning it shows them at once.
Keybindings resolve on the GTK thread; a `performable:` binding whose only remaining actions run on the terminal thread, such as a copy that needs a selection, hands that thread its keys to send when no action performs.
`Ended`, a rejection, or closing the tab ends it with a typed reason; its engine thread drops the engine only after the stream task stops.
It sends visibility from the tab's real visibility and resizes only from a shown surface's layout.
The hidden `mimux-gui dev-terminal` window, which the [oracle benchmarks](../verification.md#benchmarks) launch, feeds the same engine thread and terminal canvas from a program leading its own session on a local pseudo-terminal; the window closes when the program exits, and closing it hangs the session up and kills what outlives a grace period.
The Settings tab runs the settings picker, and the quake's [local shell tabs](../../gui/quake.md#without-a-server) the user's shell, through the same program source as window-local tabs outside the desktop's tab inventory, since the desktop closes picker-keyed tabs whenever a session opens; a program's last output reaches its terminal before the tab reports how it exited.
[The GUI guide](../../gui/configuration.md#appearance-panel) owns appearance-panel behavior.
[Port-scoped transactions](../../../crates/mimux-gui/src/desktop/appearance/shared.rs) serialize appearance edits without holding a filesystem lock across RPCs and recover previews whose owner or applying process ended.
Profile saves preserve current appearance; appearance saves preserve the remembered profile.

[The window shell](../../../crates/mimux-gui/src/window_shell.rs) validates a whole tab batch, including retiring surfaces, before mutation.
Closing a tab stops its terminal immediately but retains its surface until both workers stop; retired-tab notices are ignored.
The session window applies desktop commands and terminal notices in [bounded batches](../../../crates/mimux-gui/src/session_window/batches.rs), one redraw each, and yields to the main loop between batches, since tokio's cooperative budget does not bound a receive that glib's executor polls; each tab keeps at most one bell waiting in the notice queue, so bells cannot crowd out clipboard requests.
A user close removes saved intent, a detach or session end leaves a stopped tab, and desktop/window teardown reports no user closes.
The [session palette](../../../crates/mimux-gui/src/window_shell/palette.rs) operates on the desktop's catalog and the window's inventory, sending one request at a time; replies follow the catalog updates they cause.
While the palette shows, the previous terminal remains visible to the server.

[One terminal surface](../../../crates/mimux-gui/src/terminal_surface.rs) serves a window, and a [render thread](../../../crates/mimux-gui/src/render_thread.rs), which starts with the surface and runs while its [canvas](../../../crates/mimux-gui/src/terminal_canvas.rs) is realized, draws it: the thread owns the font grid, the cell builder, each tab's CPU cells, which tabs retain until their workers stop, and the GPU objects, in an OpenGL context of its own on GDK's EGL display.
The GTK main thread keeps layout, input, and the input method, and talks to the thread through the render view it edits and the frame slot it takes frames from; it reads cell metrics the thread publishes after each font or scale change, and the snapshot waits a bounded time for a frame of a changed geometry while [such frames come in time](../../../crates/mimux-gui/src/render_thread/geometry_wait.rs).
The thread renders each frame into a texture of the device pixels the canvas covers at the surface's scale, fractional ones included, and hands it over as a DMABUF once the GPU finished it, or read back into memory; `GtkGLArea` does not fit there, since it renders at the whole scale factor and GTK resamples its picture under fractional scaling.
Convert between the canvas's logical pixels and its framebuffer through [`SurfacePixels`](../../../crates/mimux-gui/src/surface_layout.rs), which carries the scale and the sub-pixel offset between the canvas's origin and the framebuffer's corner; after changing the canvas, run [the scale check](../verification.md#native-platforms).
Render the shown tab when its terminal publishes a frame, keeping at most one finished frame ahead of what GTK has taken and drawing the newest state once GTK takes it, draw nothing while the window is hidden, and accumulate hidden-tab damage until activation.
libghostty-vt reports cell dirtiness independently of cursor movement, so [the engine](../../../crates/mimux-terminal-engine/src/engine.rs) also publishes cursor-only frames.
While a program draws inside synchronized output (mode 2026), as tmux attached with `-T sync` does, the engine publishes the screen the program left when the hold began and nothing else, as Ghostty does, until the program ends the hold, a resize or full reset ends it, or [its bound](../../../crates/mimux-terminal-engine/src/render_hold.rs) passes; [the terminal thread](../../../crates/mimux-gui/src/tab_terminal/terminal_thread.rs) wakes at that bound without further output.
[Surface layout](../../../crates/mimux-gui/src/surface_layout.rs) applies the Agents column inset consistently to drawing, pointer coordinates, input methods, and path hover; resize the terminal after sidebar motion or dragging settles.
Keep row widgets across updates, zone changes, and row modes so hover, tooltips, and open panels survive.
Open menus, lists, and details as panels on the window's [overlay layer](../../../crates/mimux-gui/src/overlay_layer.rs), and choices as a [choice button](../../../crates/mimux-gui/src/choice_button.rs), rather than with GTK widgets that draw popup surfaces of their own, which grab the pointer and keyboard; [the popup-surface rule](../../../rules/no-gtk-popup-surface.yml) rejects those widgets in `just check`, and [the GUI guide](../../gui/panels.md#panels) owns the panels' behavior.
Build a card over the stage, as the session palette, the task picker, and the quake's session list are, from [the stage card parts](../../../crates/mimux-gui/src/stage_card.rs): the scrim and its glass, dismissal on a press outside the card, the notice, the rows with their selection, fields the card writes without hearing it as typing, and the key-hint footer, which wraps rather than cut or widen the card; each card keeps its own row builders.
Hold rows that come and go in [row columns](../../../crates/mimux-gui/src/agents_panel/row_column.rs) rather than boxes, since GTK can keep measuring a box that was empty while hidden as constant-size and give the rows that arrive in it their one-line height.
Play a row's CSS animation again through [a row mark](../../../crates/mimux-gui/src/agents_panel/row_mark.rs), which keeps the class off until a later frame, since GTK keeps a running animation whose class it finds again when it next restyles the row.
Key agent rows by thread and owning host.
[Shared lifecycle zones](../../../crates/mimux-models/src/agents/thread_zones.rs) reconcile live agents with lagging history.
The [GUI review state](../../../crates/mimux-gui/src/window_shell/agents/requests.rs) moves a row when Close or Reopen is requested, keeps its review controls disabled until the reply, and restores the confirmed state with an error notice if saving fails.
Pending reviews survive trailing history updates; accepted reviews remain until history confirms them or new activity supersedes them.

Foreground recovery applies to the active terminal generation; inactive sessions defer it until activation.
After a stream or transport loss only the session in view reconnects; the others pause and reattach when shown.
A terminal out of view when it starts, such as every tab but the one in view when the page loads, starts paused, so a page start attaches only the session in view and nothing while the page is hidden.
[The pause policy](../../../crates/mimux-transport/src/pause.rs) owns the grace periods after which a session out of view, or every session of a hidden page, detaches its stream; the browser measures them on the wall clock, because Apple's monotonic clock stops while the device sleeps.
Streams without automatic reconnect, such as a picker's, never pause, since their program would end.
Showing a paused session opens a fresh stream, so its xterm scrollback and the quick-read paths of output produced while paused are lost; tmux keeps the history, and tab marks keep coming from the activity stream.
While the page is hidden, every stream reports its session's output as withheld, which stops its traffic until the page returns: a tmux attachment stops its output at the multiplexer, [the bridge](../../../crates/mimux-server/src/stream.rs) drops output already read, and the next view repaints the current screen on the same stream, after a CAN that ends any escape sequence the dropped output cut short.
A herdr-core attachment keeps its attach channel while withheld, and the bridge drops its output, because herdr-core gives a terminal that no viewer sizes its own large unattended size: closing the channel would resize the program when the page steps away and again when it returns, and programs such as Claude Code draw their conversation again on each resize, which puts repeated lines into a main-screen history and moves a fullscreen one's reading position; on return it attaches the terminal again on a new channel before closing the old one, so the terminal keeps the viewer's size throughout.
When the attachment fails to stop its output, the bridge sends output again and asks the attachment to repaint: tmux redraws the client with `refresh-client`, and herdr-core attaches the terminal again.
Other attachments keep sending while withheld, such as direct shells, whose PTY must keep draining, and relays to hosts whose server predates withheld output; otherwise the server keeps reading an attached PTY, since buffering stalls and dropping bytes desynchronizes the multiplexer.
A terminal resume probe's nonce acknowledgement retains the stream and renderer; a deadline from [measured probe round trips](../../../crates/mimux-transport/src/round_trip.rs) opens a replacement when no reply arrives.
The foreground deadline includes the probe, HTTP bootstrap, WebTransport readiness, and terminal handshake; subsequent attempts use the ordinary retry budget.
An unanswered opening retires the shared transport only if no stream has received a response since that attempt started.
Retiring a generation cancels its bootstrap and closes its transport; obsolete callbacks cannot clear its replacement.
Activity streams reopen on resume through their `ResumeStrategy`, and saved-tab subscriptions restart with a bounded initial response.
The application coordinates visibility, persisted page return, and online events; background terminal retry timers and saved-tab retries pause until the page returns.
On `pagehide` the page closes its stream session, so the server ends its streams at once instead of after the QUIC idle timeout; a page the back-forward cache restores opens a new one.
Foreground return restarts exhausted transient retries while preserving server rejections and direct-shell reconnect policy.
The browser retains bounded input during the probe, or while a paused session reattaches, and releases it after acknowledgement or the new stream's handshake.
A fresh multiplexer stream resets the renderer through its write queue, so output queued from the previous stream cannot reach the replacement; keep generation checks so obsolete runtimes cannot update it.

## Renderer sizing and repaint

Browser terminals use xterm's built-in DOM renderer.
Every session shares the terminal viewport, so [the visible renderer](../../../crates/mimux-browser/src/views/terminal/terminal_runtime/terminal_session_runtime.rs) publishes its fitted grid per font size.
A hidden session attaches at that grid, so switching tabs does not resize the program.
[The browser remembers the grid](../../../crates/mimux-browser/src/views/terminal/terminal_grid.rs) across launches, so sessions restored behind Home connect without waiting for a terminal to be shown; with no grid for the font size, a hidden session attaches at the renderer default.
A hidden session keeps its size until activation, which fits it and sends any change.
[The xterm adapter](../../../crates/mimux-browser/src/views/terminal/terminal_runtime/terminal_renderer/xterm_renderer.rs) opens xterm at its first fit with layout, because a hidden host measures glyphs as zero-width.
While the software keyboard is shown, fits keep the row count and refit only columns as long as [the cursor block](../../../crates/mimux-browser/src/views/terminal/terminal_model/terminal_cursor_block.rs) fits above the keyboard, so keyboard toggles do not resize agents or shells.
A program on the alternate screen that hides its cursor outside a synchronized redraw, as pwf tui and gtl tui do while no text field has focus, has no cursor block, since its cursor rests wherever it last drew; [the xterm adapter](../../../crates/mimux-browser/src/views/terminal/terminal_runtime/terminal_renderer/xterm_renderer.rs) follows the cursor visibility programs set.
herdr-core passes the program's switch to the alternate screen on to the browser, while tmux keeps its client on the alternate screen for every program, so under tmux a hidden cursor alone marks such a program.
[The renderer host stylesheet](../../../crates/mimux-browser/src/views/terminal/terminal_session_renderer_host.scss) shifts a grid taller than its host so that block ends at the host's bottom edge; closing the keyboard reveals the covered rows.
A session without a cursor block, or whose block outgrows the covered host, fills it until the keyboard hides, so full-screen programs such as task lists and editors lay out for the visible rows.
A fit that leaves the view at the end of the history keeps xterm's scroll area there too, so after the terminal loses rows or columns the next swipe scrolls from the last line rather than from where that line was before.
The server receives renderer dimensions only after a resize burst settles.
After a handshake or a sent resize, the renderer holds its repaint with synchronized output until output goes quiet, its deadline passes, or the user types.
