# Neovim plugin changes

Follow [verification.md](verification.md).
Use `tdd` for test work and `rust-error-handling` for child-process failures.

## Scope and owners

The plugin finds tasks, notes, and saved file contents, previews them, and opens their real Markdown files.
Neovim owns ordinary text editing and saving; task creation, metadata actions, lifecycle changes, and reference insertion belong outside the plugin.

- Commands and `<Plug>` mappings: `plugin/pwf.lua`.
- Configuration and public entry points: `lua/pwf/init.lua`.
- Child lifecycle and request correlation: `lua/pwf/client.lua`.
- Editor context, record requests, result locations, and file opening: `lua/pwf/records.lua`.
- Combined picker and previews, the only fzf-lua consumer: `lua/pwf/picker.lua`.
- Child process: `crates/pwf-nvim`, built as the `pwf-nvim` binary of `pwf-app` with its opt-in `nvim` feature.
- MessagePack-RPC framing: `msgpack_rpc.rs`; request parsing and replies: `protocol.rs`.
- Combined summaries and content rows: `record_list.rs`; bounded server summary reads: `task_list.rs` and `note_list.rs`; project inference: `project_scope.rs`.
- Process contracts: `crates/pwf-tests/tests/plugin.rs`.

## Picker

`:Pwf`, `:Pwf tasks`, `:Pwf notes`, `<Plug>(pwf-tasks)`, and `<Plug>(pwf-notes)` open the same combined picker.
The picker starts with task summaries, including task tags, and searches only their IDs, ignoring case.
Open its window before the record request finishes; accept input while loading and stream the prepared rows into the existing picker.
Titles and tags remain visible but do not participate in matching.
Compact task queries such as `nova1`, `nova-1`, and `nova0001` rank `NOVA-0001` before other fuzzy ID matches.
Groups and blockers with folded tasks take one row, as [`group.md`](group.md) describes: a group row shows its representative's ID, `⏵ path (count)` with the chevron and bold path in the group's color, and the representative's title; a blocker row shows its ID, `⏵`, its title, and `(+count blocked)`.
Both end with their other tasks' IDs, faint, and those IDs are matched too, so typing a member's ID finds its row.
Enter, or another open key, on a folded row opens a picker of its members, with the query kept: a group lists its tasks, nested groups, and blocker rows, and a blocker lists itself, then its dependents.
Members fold again, so nested rows open further pickers.
Folded rows preview their representative or blocker.
Blocked tasks render faint and italic, identifier and title, through fzf's ANSI styles.
Ctrl-G switches to saved task and note body lines, shown with record ID and source line, and back to task IDs.
Content mode searches its complete visible rows with fzf fuzzy matching.
Switching modes retains the query and uses the loaded dataset without requesting the server again.
Previewing and opening use the prepared local path; content rows open at their source line.

Enter, Ctrl-S, Ctrl-V, and Ctrl-T open in the current window, a split, a vertical split, or a tab.
Alt-G changes project/global scope; Alt-S chooses active, backlog, done, cancelled, or all tasks; note contents remain searchable under every status filter.
These filter changes rebuild the dataset and retain the query and search mode.
Reopen the picker to refresh saved content and external changes.
Closing it cancels any pending request and releases the listing; PWF pickers disable fzf-lua's resume snapshot and hide profile.
Show hidden-record counts and a project/status narrowing hint in the window title after loading.
Unsaved text remains owned by Neovim buffers; the plugin never replaces it or forces a write or reload.

`setup` selects the initial `task_scope` (`project` or `global`), `task_status`, and `task_limit`.
Defaults are project scope, active tasks, and a hard cap of 50 for each record kind.
Clamp larger configured or protocol limits to 50; smaller limits remain supported.
Search operates only on loaded records; changing scope or status loads a fresh capped set.
Project inference checks the current file before the working directory, expands home shorthand, resolves symlinks, and selects the deepest active project task/source directory containing the path.
No inferred project means all active projects.

## Data preparation

The child reads active projects once, then lists task summaries and note summaries under the requested cap.
Task listing uses one `TREE` `ListTasks` summary page of at most 50 top-level rows without task bodies; their members come along, nested at most 64 levels.
Top-level rows, a group's members, and a blocker's dependents list in identifier order.
Note listing uses sequential project-scoped `ListNotes` calls with the remaining cap, or one record after the cap is full to obtain the exact hidden remainder.

The child opens only the task paths returned by the server and the selected notes' canonical filenames.
Task filenames may differ from their IDs; use the returned paths instead of scanning directories.
Read saved bodies on the blocking worker; keep parsing and row preparation out of Lua's editor loop.
Include ignored files and exclude frontmatter from content rows; read files from the selected records.
Sanitize control characters in display text so file contents cannot inject picker rows or fields.
Rows carry hidden ID and line fields; paths remain in a separate ID map, never shell commands.

Bound frontmatter reads to 1 MiB, each selected body to 4 MiB, retained record data and display rows to 64 MiB each, and local preparation to ten seconds.
Exceeding a bound fails visibly rather than silently returning partial contents.
Keep explicit hidden-record counts for the caller-selected cap.

fzf-lua deep-copies table previewers, so custom previewer classes must be instantiated through `_ctor`.
Its callback cache also retains picker closures; feed rows through the batch-write callback and clear each view's listing after its close actions finish, including previews and mode toggles.

## Child protocol

Command registration and `setup` load no picker or client modules and start no jobs, timers, watchers, or polling.
Invocation checks fzf-lua before loading the record client.
Lua starts a child with `jobstart(..., { rpc = true })` only when a request needs it and passes `--protocol`.
Pending requests share that child; settling the last request stops it immediately, even while the picker remains open.
Each request returns a cancellation callback and cancels and closes its deadline timer when it settles.
Cancelled requests settle once, and stopped children cannot fail a newer child's requests.
Change `PROTOCOL_VERSION` in Lua and Rust together for incompatible changes; the child rejects mismatches.
Protocol 7 exposes only `list_records` with `context_paths`, `status`, and `limit`.
Its reply contains separate `names` and `contents` rows, a `files` map from record IDs to paths, including every folded task, a `folds` map, `hidden`, and an optional inferred `project`.
A row is a hidden key, a hidden line number, and tab-separated visible fields; the picker sets `--delimiter` to a tab, `--tabstop=1`, `--with-nth=3..`, and, for IDs, `--nth=1,3`.
Task rows are keyed by task ID and show the ID and text.
Folded rows are keyed `fold:ID` or `group:PROJECT:PATH` and add their members' IDs as the third visible field; `folds` maps each key to the `preview` record ID, a title `label`, and the member `rows`.
Content rows keep one visible field.
There are no mutation, confirmation, draft, reference, or per-preview RPC operations.

Both directions use notifications only.
Lua sends `request` with an ID, operation, and parameter map; the child replies through an `nvim_exec_lua` notification calling `require("pwf.client").resolve(id, reply)`.
A reply is `{ status = "ok", value }` or `{ status = "failed", message }`.
The child logs `nvim_error_event` and answers unexpected Neovim requests with errors so blocking `rpcrequest` calls cannot hang the editor.

Keep MessagePack-RPC in-house on MIT-licensed `rmpv`.
Do not adopt `nvim-rs`: it is LGPL-3.0 and brings Tokio's full feature set and futures 0.1 compatibility crates.
Build replies as explicit `rmpv` maps; structs serialize as arrays and string enums need `serde(try_from = "String")`.

Every request settles exactly once, with at most 16 in flight, a ten-second child deadline, and a fifteen-second Lua deadline.
Child exit fails pending callbacks with recent stderr.
The child connects to the tasks module on mimux-server's local socket on first use and retries failed connection setup on the next request.
A release mismatch ends the child so the next request starts a fresh executable.
Stdout carries protocol messages only; diagnostics go to stderr.

## Verification

`just tasks test-process` runs `crates/pwf-tests/tests/plugin.rs` in headless Neovim and fzf against release `pwf` and `pwf-nvim` binaries and the isolated test server, loading the plugin from `crates/pwf-nvim/runtime`.
Cover combined summaries and body rows, scope/status/cap behavior, source line locations, literal file contents, buffer protection, the read-only protocol, and child failures.
Cover idle registration/setup, missing picker dependencies, concurrent child reuse, request bounds, cleanup after success, failure, or timeout, restart from callbacks, and closed-listing release.
Cover opening before results arrive, cancellation during loading, and cancellation while another request shares the child.
Keep parsing and project inference decisions in unit tests.
Cover ID-only filtering and compact task ID ranking with the real fzf matcher, including member IDs of folded rows and the nested member pickers they open.
Smoke-test the picker with real fzf-lua: type a compact task ID, confirm it ranks first and title-only queries do not match, press Ctrl-G to switch to contents, type a body-only query, inspect previews, and open the selected line.
For folding, type a folded member's ID, open its row, and open the member from the nested picker; run Neovim in a private, detached tmux server rather than a window.
