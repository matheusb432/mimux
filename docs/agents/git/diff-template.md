# Diff rendering

mimux-gui's git window and offline `file://` artifacts share domain data and `gtl-parser` semantics.
The desktop requests bounded application-projected rows; artifacts own their unified HTML projection and render complete content before writing the document.

## Ownership

- `gtl-parser` classifies diff text into pure semantic values.
  It must not return HTML, CSS, protobuf, or renderer tokens.
- `gtl-application` owns parser lifetime, source lookup, view identity, and projection into handwritten viewer rows.
- `gtl-wire` owns the viewer contracts and transport codecs.
  `gtl-server` streams application rows; `gtl-client` decodes them.
- mimux-gui's git window and the terminal UI hold presentation state and render typed rows; neither owns diff parsing.
- `gtl-infra`'s artifacts module parses complete application diff sources and owns its static HTML renderer.

Use [row streaming](diff-streaming.md) when changing identities, paging, caching, or row transport.
Use [raw artifacts](raw-artifacts.md) when changing offline HTML, native folding, CSP, or asset packaging.

## Terminal pager

`gtl tui` opens the terminal pager as the diff screen of the [terminal UI](terminal-ui.md), above its Overview, and `gtl diff tui` remains a compatibility entrypoint with the same arguments.
The Ratatui pager in `gtl-tui` opens `ReadTerminalPages` through `gtl-client`; `gtl-cli` builds the request and renders failures.
Each bidirectional stream owns one immutable comparison without creating desktop tabs, history, or artifacts.
Opening sends file summaries, commits, row counts, hunk positions, and at most 128 initial rows within a 4 MiB page budget.
Metadata and search matches travel in bounded batches of up to 128 entries and 512 KiB so large file lists cannot flood the transport with tiny frames.
Subsequent sequential requests project only demanded row windows or search the retained source.
Request sequence numbers and checked file/range coordinates reject mixed or out-of-order replies.
Closing the stream releases its source; four readers and two CPU workers bound server concurrency.
Reads have a two-minute deadline, idle sessions expire after one hour, and total lifetime is one day.
`gtl_infra::git_client::with_read_deadline` kills a snapshot's or page open's Git processes and their descendants at that deadline or when the client leaves, and its blocking work keeps its worker and reader permits until it has returned.
It sets no output cap: a comparison captured only to list its commits has no snapshot budget, so what bounds Git output is the deadline and what bounds a successful read is the snapshot budget applied after capture.
The legacy `ReadTerminalDiff` snapshot RPC remains available to older clients.
`ReadTerminalOverview`, owned by `crates/gtl-application/src/diffs/read_terminal_overview.rs`, returns a comparison's commits with each one's first-parent files, the comparison's files, and the uncommitted files as numstat line counts without rows, through the paged diff's ranges, extension filter, and rename detection.
`crates/gtl-wire/src/terminal_diff/overview.rs` caps it at 256 listed commits plus a total count, 256 listed files per commit and 2048 per comparison or working tree with totals over every file, and a 2 MiB budget, and the terminal diff service runs four overview reads at a time, each under a 120-second deadline that `gtl_infra::git_client::with_deadline` applies to its Git processes, killing any still running so the read releases its slot.
Git capture and source indexing still scale with the raw comparison; highlighting, transfer, terminal sanitization, and wrapping follow requested pages.
Capture only the requested context density, and use source-line anchors when refreshing or changing context.
Terminal state, wrapping, search, and navigation belong to `crates/gtl-tui/src/`.
Locate logical rows through file ranges and sparse height sums without allocating an entry for every offscreen line.
Measure wrapping only as the viewport or scrolling reaches rows, including backward scrolling and jumping directly to the last page.
The client evicts row pages beyond 32 pages or 8 MiB, retaining one page when terminal escaping expands it past that byte target.
Eviction removes wrap points with the text; numeric height measurements preserve scroll position.
Pending navigation retains its remaining distance so scrolling beyond the cache never restarts from an evicted origin.
Search matches and selections retain logical row identities; scroll progress uses logical rows and the visible fraction of a wrapped row so measuring other rows does not move it.
Use snapshot, row, batch, and page limits from `crates/gtl-wire/src/terminal_diff.rs` and its `pages` module; reject oversized sources without truncation.
Snapshots stream the comparison's commits, newest first, before its files and count them in the same budget.
A request may select one listed commit; its files then show that commit's own changes against its first parent, and an unlisted selection falls back to the whole comparison with a note.
A request may instead show uncommitted changes against `HEAD`, like the viewer's `SetViewerModifiedFiles`, while still listing the comparison's commits.
The comparison header states what its files show as a `TerminalChanges` value: the comparison, a listed commit, or uncommitted changes.
The diff's scope comes from the Overview row that opened it, or from the section `[` or `]` moved to.
Concurrent-read and stream-timeout bounds belong to `crates/gtl-server/src/services/terminal_diff.rs`.
Syntax spans use the indexed parser's bounded hunk cache and the wire code-span contract.
Count span storage in the snapshot budget and validate offsets before display.
Remap offsets when escaping controls and expanding tabs; preserve styles through wrapping and horizontal clipping.
Wrap rows at Unicode line-break opportunities or before an overflowing space; when that would split a word or leave only indentation, prefer an identifier boundary to a grapheme split.
Size each file's gutter for its own line numbers; colours alone mark added and removed rows, and `NO_COLOR` keeps `+` and `−` markers.
Dragging diff text selects graphemes; releasing sends the displayed text through Crossterm OSC 52 to the terminal clipboard, capped at 64 KiB without truncation.
Inside tmux, a background `tmux load-buffer -w -` command receives the selection on stdin, so copying also works with `set-clipboard external`.
Clipboard writes run one at a time with a three-second timeout and retain only the latest pending selection; shutdown waits for them.
Copy omits gutters and inserts newlines only between logical rows, retaining expanded tabs and escaped controls.
Paged selections read their exact range from the immutable server source, including uncached rows; the 64 KiB refusal is an item result that keeps the session open.
Selection stores logical entry and byte endpoints, survives wrapping and resizing, and clears when snapshot content, context, or file order changes.
Only visible selected cells receive an extra background style; copied text is allocated only on release.
Esc clears a selection before quitting; terminals that support it can use Shift-drag for native selection.
Wheel events move two rows in the diff and one in help.
Derive controls and mouse hit regions from screen geometry in `Pager::prepare_frame`; rendering only reads the pager.
The status area grows to fit a wrapped status message, up to six rows or a quarter of the terminal height, so failure details stay readable on narrow terminals.
The pager reads the viewer's effective theme and the `[tui_keybindings]` table when loading or refreshing a comparison.
Its compiled palettes match the desktop SCSS tokens, including syntax classes and diff gutters; palette tests verify equality and composite transparent backgrounds into terminal RGB colours.
Cache terminal styles outside the render loop and preserve `NO_COLOR`.
Buffer terminal output and coalesce input for one millisecond when scheduling an idle redraw, keeping the 16-millisecond frame limit.
`runtime::frames` makes one exception: the frame that replaces the top screen's loading placeholder with an opened diff's first content or the Overview's first section content draws as soon as that content is applied, once however many tasks finish together.
A pending frame's deadline must not move with new input; completed background tasks and due frames take priority over input so sustained bursts cannot starve them.
`[tui_keybindings]` is separate from the viewer's `[keybindings]`: `gtl_models::tui_keybindings` accepts one chord or a list per action, rejects chords a terminal without keyboard enhancement reports as another key, and rejects a chord bound to two actions in one scope (diff, help, confirmation dialog, projects, settings, or overview).
`crates/gtl-tui/src/keys.rs` normalizes crossterm events before lookup; Ctrl-C always quits, and the search and filter fields type unmodified characters before bindings apply.
Help, toolbar and dialog labels, and key hints derive from the same table; each screen's help lists only its own actions, navigation first.
The diff fills the screen below a one-row header, with no side panels.
Its toolbar holds only `{ } File`, `/ Find`, `[ ] Project`, and the exit; clicking a pair's leading key steps back and the rest steps forward, as the paired actions would.
`?` help lists the diff's other keys, including wrapping, context, matches, refresh, and push.
A diff opened on a file shows that file alone: its layout covers only that file's entries, so scrolling, page motion, `go_to_start` and `go_to_end`, hunks, search matches, the scrollbar, and selections stay within it.
The header names the file with its `M`, `R`, `A`, or `D` status and colour and its line counts, the pane title its place among the files, and the status line the file's counts; the letters remain visible with `NO_COLOR`.
`previous_file` and `next_file` (`{` and `}`) replace the shown file with its neighbour in the files order and reuse the open stream, its row pages, and its search; the first read anchors at the file so the initial page carries its rows.
A file the refreshed diff no longer lists falls back to every file with a note.
Without a file, the diff scrolls continuously through every file in scope, and `{` and `}` jump between their headers.
`previous_hunk` and `next_hunk` (`(` and `)`) move between hunks.
`previous_project` and `next_project` (`[` and `]`) replace the diff with the previous or next Overview section's whole comparison, wrapping at both ends, and move the Overview's highlight to that section's header so `quit` lands on it.
A continuous diff stays continuous from the top; a one-file diff opens the section's first file in the shared `files_sort` order, or every file when the section has not loaded or lists none.
An explicit comparison has one section, so they report Only one comparison.
The files order follows the shared `files_sort` preference, by path or by changes like the viewer's `diff_files_sort`, which also orders the Overview's files panel, so stepping visits files in the order that panel lists them.
`move_left` and `move_right` pan an unwrapped view and do nothing while lines wrap.
The `[tui]` table holds the terminal wrapping, full context, and files sort apart from the viewer's `wrap_lines` and `diff_files_sort`, so a phone terminal keeps its own display.
The terminal UI reads it at launch and sends each change through `EditSettings` with only the changed fields, one save at a time; quitting waits up to three seconds for the last save, and refreshing keeps the current display.
`push` (`p` by default) pushes the shown commit, or else the newest listed one, like a viewer diff: the snapshot header carries its `TerminalCheckout`, and text comparisons and uncommitted changes cannot push.
The pager creates a `CreateViewerPush::Terminal` operation from [viewer push](viewer-push.md), so the server refuses a commit the branch no longer contains with a refresh hint and leaves uncommitted files local.
`gtl-cli` passes the `gtl push` confirmation wording and failure text through `gtl_tui::Presentation`; the dialog keeps both actions whole down to the minimum terminal width.
`[tui_push].confirm` alone decides whether the dialog opens; planning, starting, and watching the push run as background tasks.
Quitting waits only for an unacknowledged start, because the server owns a started push.
A completed push updates project status and keeps the open diff and its position; the header marks it `✓ pushed`, or counts the pushed commits among several, and Refresh rereads the Overview section's kept comparison so the pushed commits stay shown, as [terminal UI pushes](terminal-ui.md#pushes) describe.

## Diff text

`gtl diff --patch` and `gtl tui --patch` upload text through the client-streaming `StoreDiffText` RPC.
`crates/gtl-wire/src/diff_text.rs` bounds upload pieces, duration, and concurrency; `DIFF_TEXT_BYTES_MAX` bounds the whole text.
`gtl_models::diffs::DiffText` pairs the text with its SHA-256 `DiffTextId`.
`crates/gtl-application/src/diffs/text_diff.rs` normalizes text to the Git capture shape before the shared splitter and builds views with a `ViewOrigin::Text` origin.
`store_diff_text` validates text before storing it in `diff_texts` and prunes the oldest texts that no saved tab or history entry names.
Text recipes are pinned and have no probe, live refresh, modified files, push, editor, full context, or active-branch commit search.
Their review marks share `DiffReviewScope::Text` in `diff_text_file_reviews`.
Text views keep filter-hidden files because no source can be read again; their filter belongs to the tab.

## Remote diffs

`gtl diff --remote` and `gtl tui --remote` send the raw origin and range through the `ResolveRemoteDiff` RPC, then show the stored text ID like `--patch` text.
`crates/gtl-application/src/diffs/remote_diff.rs` parses github.com origins and `BASE...HEAD` ranges into a `RemoteDiffKey`.
`resolve_remote_diff` answers with the cached text unless the request sets `refresh`, and otherwise with the one GitHub request to send.
`crates/gtl-cli/src/github_cli.rs` sends that request with a bounded `gh api --include` call that disables gh telemetry and update checks, then streams the status, rate-limit header, and body through the `StoreRemoteDiff` RPC.
`store_remote_diff` classifies GitHub's status, validates the diff, and caches it in `github_compare_diffs`, which evicts the least recently used entry beyond 64; `store_diff_text` never prunes texts it names.
The CLI forwards GitHub's answer without interpreting its status or body.

## File filters

The git module saves at most one extension filter per repository root in `git_repository_extension_filters`; `config.toml` has no diff exclusion keys.
A filter either hides its listed final extensions or shows only them, and an empty extension set is inactive.
A viewer tab starts from its repository's saved filter; the Files panel filter changes that tab and saves the filter for the repository.
Artifact renders apply the saved filter and include it in the range-reuse key.

Per-tab session filters in the Files panel apply only to the desktop view.
The Unreviewed filter uses shared, persisted review marks for exact file comparison content.
`DiffReviewContentId` hashes the canonical compact source and path, independent of display settings; Git capture uses full object IDs and fixed compact context.
The review mutation saves its exact repository, path and content identity, then publishes a viewer version change.
Persistence retains the 16 most recently marked versions per repository path.
Change-kind and text filters hide files in each viewer over the server's file summaries; the server's scoped find reports which files contain the text.
The changed-since filter is server tab state: recomputing the tab starts its diff and commit list at the newest first-parent commit older than the cutoff, and uncommitted changes stay visible.
The `diff_files_sort` setting orders the Files panel and the document.
A filtered or reordered file list derives its own client content identity, so cached rows and geometry never pair with another list.

## Review comments

`gtl_models::diffs` owns comment values: `ReviewCommentAnchor` pairs an old or new `ReviewCommentSide` with an ascending `ReviewCommentLines` run, and `ReviewCommentText` keeps verbatim text with a visible character.
The git module stores comments in `git_review_comments` under the tab's `ReviewComparison`, which encodes the repository and unpinned operation, or a text diff's label, so pins and tab names never separate comparisons.
Creating a comment resolves the identity's file and density, requires both anchored lines on one side of a single hunk, and saves the covered unified rows as the excerpt with the file's `DiffReviewContentId`.
Each comparison keeps at most `REVIEW_COMMENTS_PER_COMPARISON_MAX` comments; edits replace only text, and deletes are idempotent.
The shell attaches comments to the files the active view shows: comments on the shown content carry their thread row and covered rows for the identity's layout, and comments on other content are outdated and carry their excerpt.
Comments on paths the view no longer shows stay stored until those paths return.
`ExportViewerReview` covers every shown file regardless of viewer filters.
Markdown lists files in `diff_files_sort` order, current comments before outdated ones, each with a fenced `diff` excerpt longer than any backtick run in it.
The HTML export renders the artifact with threads beneath their unified rows and outdated comments under each file header, then keeps the newest 64 under `<data root>/artifacts/reviews`.
The git window does not show review comments; the services keep them for the standalone releases' viewer and the HTML export.

## Presentation contract

Add typed parser variants for new diff meaning; a new handwritten viewer row variant changes the viewer protocol, which the git window and the module share.
Update the artifact's separate projection when the new meaning changes offline output.
The application limits desktop source rows to 500 Unicode scalar values and reports omitted characters.
Full source remains available to indexed search and bounded desktop copying.
Native source drags use one transparent read-only Slint TextInput to obtain the same shaped UTF-8 caret geometry as each complete colored source line.
The source map converts expanded tabs and wrapped fragments back to original grapheme byte ranges.
Copying clips original source at grapheme boundaries; the display's 500-scalar prefix may end inside a full-source grapheme.
The bridge depends on pinned Slint 1.18.1 cursor and anchor properties; SDK updates require public pointer, keyboard, clipboard, and visible-paint verification.
The monospace grid remains a fallback for geometry and pure tests, with approximate bidirectional and fallback-font positions.
The gutter and keyboard retain whole-row selection, and Select All copies the complete new side independently of virtualized rows.
Artifacts embed complete lines and collapse previews longer than 500 Unicode scalar values using native HTML disclosure.

Artifacts own separate row rendering and CSS in `crates/gtl-infra/src/artifacts/`; do not make the terminal UI's renderer and theirs depend on each other.

Run focused tests for the owning crate, then [the root gates](../../../AGENTS.md#verification).
