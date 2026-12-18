# CLI changes

Follow [`architecture.md`](architecture.md) for ownership and [`verification.md`](verification.md) for completion gates.

## Authorities

- Root clap routing: `crates/pwf-cli/src/command.rs`.
- Leaf arguments, request mapping, and rendering: the owning module under `crates/pwf-cli/src/`.
- Shared summaries, aligned field rows, and confirmation presentation: `crates/pwf-cli/src/render.rs`.
  Dialoguer answer collection lives in `crates/pwf-cli/src/confirmation.rs`.
- Local IPC calls and stream protocols: the matching feature client under `crates/pwf-client/src/`.
- Generated/native conversion: the matching module under `crates/pwf-wire/src/proto/`.
- Transport checks and status mapping: the matching service under `crates/pwf-server/src/services/`.
- Exact public command contract: the owning clap definitions and help from the release `pwf` that `just tasks test-process` builds.
- Binary behavior: `crates/pwf-tests/tests/binary.rs` and its modules.
- Cross-process user journeys: `crates/pwf-tests/tests/e2e.rs` and its modules.
- Managed-project persistence and migration behavior: [`migrations.md`](migrations.md).

Use the checkout's release binary when inspecting help; the installed `pwf` may lag the source being changed.

## Change contract

Cover stdout, stderr, exit status, and subprocess protocols at the binary boundary when they are contractual; [verification.md](verification.md) owns test selection and gates.
Derive rich help from clap documentation and avoid freezing incidental prose in tests.
Write requested data to stdout and diagnostics to stderr; machine-readable output contains its documented format.
Treat defaults, aliases, ordering, normalization, and rejection behavior as compatibility decisions.
Keep core behavior portable across Linux and Windows; report unavailable host integrations explicitly.
[Architecture](architecture.md#client-boundary) defines the CLI's dependency boundary.
A breaking CLI or RPC change can require matching [MCP tools](mcp.md).

## Exit status

Successful commands exit 0, and clap usage errors exit 2.
Other failures exit 1, including every error the server answered.
Two transport outcomes have their own codes so that callers can decide whether a retry is safe:

- 69: the CLI could not connect to the server, the server never answered a read, or a confirmation stream was lost before its decision took effect; the server wrote nothing.
  A session may already have created its worktree on this host by then.
- 75: the server never answered a mutation, so it may or may not have been applied.
  Commands that accept `--request-id` print the generated ID; rerunning with it applies the change at most once.
  Other mutations ask the caller to inspect current state before retrying.

`pwf doctor` keeps its own exit convention below.

## Server diagnostics

`pwf doctor` reports a status, detail, and recovery action for each check.
`--json` writes only the report to stdout.
Exit status 1 means at least one check failed; warnings alone return 0.
Checks cover the executing CLI, the local endpoint, RPC health and version, and the tasks module's own checks, which `SettingsService.Diagnose` answers: user-settings validity, the boxes it replicates with, task conflict copies left for review, and [duplicated task IDs](task.md#duplicated-task-ids) with their files.
`pwf server status` reports whether the module answers; `pwf server install`, `start`, `restart`, `stop`, and `uninstall` point at `mimux up` and `mimux down`, since mimux-server hosts the module.
Normal connection failures point to `pwf doctor`; detailed transport causes remain in its report.

## Portable data

`mimux data export` and `import` carry the tasks module's tables with mimux's database; pwf's settings files and task directories stay where they are.

## Task body input

`pwf task add <project> <TITLE_OR_SHORTHAND>...` joins the positional words into shorthand when `--body` is omitted; the leading text becomes the title.
With `--body <MARKDOWN>`, those positional words supply the title and the body is verbatim Markdown.
`add` has no title or per-section flags.
`pwf task edit --body <MARKDOWN>` replaces only the body and may accompany `--title` and metadata edits; an empty value clears the body.
`--body` conflicts with the shorthand flags `--replace-body` and `--append-body` (`-a`).
`--replace-body` replaces the title and body using shorthand; `--title` replaces only the title and may accompany `--append-body`.
`pwf task edit --report` and `--commits` amend a done or cancelled task; [`task.md`](task.md#lifecycle) owns which edits closed tasks accept.
[`task.md`](task.md) owns the content rules, and [task bodies](../../tasks/task-bodies.md) provides command examples and shell quoting guidance.

`pwf task sections [PROJECT]` prints `Preset: <name>`, one `<marker>  <heading>  <item style>` row per section, and the shorthand rules.
Omitting the project selects the global preset, and paused projects apply their override.
`--json` writes one object with `preset` and `sections`, whose entries contain `marker`, `header`, `heading_level`, and `item_style`.

## Task creation output

`pwf task add --json` writes the created task as one object in the `task get --long=json` shape, read back after creation, plus `created_groups`, the group paths the creation added, which is empty for a replayed request ID.
A failed read-back exits 1 and names the created ID.
`--dry-run` describes the task without creating it, as `Would add task: TITLE`, aligned fields for the project and supplied metadata, and the body; with `--json` it writes the same object shape with a null `id` and `created`, `active` status, and no `created_groups`.
A dry run resolves the project as creation does and renders shorthand through `RenderTaskShorthand`, while `--body` input needs no rendering; blockers and groups are not checked.
It conflicts with `--request-id`.

## Request IDs

`pwf task add`, `pwf task add from-file`, `pwf task clone`, and `pwf task edit` accept `--request-id ID` and otherwise send a new random ID.
Rerunning one of them with the ID from an unknown outcome returns the first result instead of applying the change again; reusing an ID with different inputs fails.
[`task.md`](task.md) owns the server contract.

## Multiple task IDs

`pwf task done`, `remove`, `get`, `cancel`, `edit`, `backlog`, `activate`, and `clone` accept one comma-separated ID argument, including through `--id`: `pwf task edit ALP-0001,BET-0002 --priority high`.
Nounless forms accept the same input, such as `pwf backlog nova175,nova177,nova176,nova174`.
Each ID is normalized before any task operation; empty entries and duplicate IDs are rejected.
The existing single-ID and split project/number forms remain supported.

Mutations apply the same flags to each task in input order.
Each task retains its usual lifecycle, dependency, and removal-confirmation checks.
A failure stops the batch and reports earlier successes; those changes remain applied.
`edit --request-id` and `clone --request-id` require one task so a replay key cannot be reused for different mutations.
Batch edits and clones without the flag generate a key per task.

`get --path` emits one path per line.
Multiple JSON reads return one array in input order; a single read keeps its object.
Markdown reads retain each task's source, separated by a newline.

## Task text queries

`pwf task query TEXT...` searches task IDs, titles, and bodies through the server's `SearchTasks` RPC.
Every query word must match a contiguous substring or a single word within one insertion, deletion, substitution, or adjacent transposition.
Typo tolerance applies only to lowercase, unaccented alphabetic query words of 5 to 64 characters.
It never joins scattered letters across words, lines, or fields.
Matches needing fewer typo corrections rank first, then title matches before body-only matches, then relevance, then newest first.
Lowercase queries ignore case and accents; uppercase letters and accented query characters retain their specificity.

With a semantic provider configured in `[search]` ([`settings.md`](settings.md)), a search over all fields asks that provider which tasks are relevant instead.
The resident server offers IDs and titles for up to 400 tasks in scope, with local matches first.
Providers can select related tasks without the query words.
Semantic matches supplement local matches in IDs and titles; a provider cannot remove a heading match.
Body-only matches still require semantic relevance.
Heading matches rank before tasks only the provider selected, so provider selections cannot push a heading match past the limit.
Within each of those two groups, active tasks rank before backlog tasks, then completed and cancelled tasks.
Provider relevance orders each status tier, followed by heading matches the provider left out, in local order.
The result limit applies after this merge and ordering; hidden-result counts include qualifying matches beyond it.
Provider failures preserve local matches with the same status preference.
Field-specific searches retain their local text ordering.
An exact task ID, ignoring ASCII case and surrounding whitespace, uses local ranking without a provider call.

Claude runs through `claude -p` with thinking disabled, no tools, MCP servers, settings files, or CLAUDE.md, and `crates/pwf-infra/src/task_search_ranker.md` as its whole system prompt.
OpenAI Decisions sends one HTTP request with a relevance-score question per candidate, using a shared query and four levels from unrelated to exact match.
A task qualifies when the answer's level probabilities make it more likely directly relevant or an exact match than unrelated or loosely related.
The answer's score, the probability-weighted mean level, cannot decide this: an uncertain answer, spread evenly over the levels or split between unrelated and exact match, averages the middle of the scale.
Qualifying tasks rank by that score, highest first; local candidate order breaks ties.
Short queries name a topic, so tasks substantially about that topic qualify without requiring a specific requested action; a query naming something a task neither mentions nor clearly concerns makes it unrelated.
The resident server reuses its HTTP client.
A valid Decisions answer with no qualifying tasks adds no semantic matches; retained heading matches can still produce results.

Provider errors, missing credentials, invalid or incomplete answers, and a 15-second deadline fall back to local ranking.
Empty Claude output also falls back.
At most four semantic searches run concurrently; excess requests use local ranking immediately.
The server logs each fallback as a warning with the provider and its reason.
`--on:title` and `--on:body` always use the server's text ranking.

`--on:title` searches only titles, and `--on:body` searches only bodies.
They are mutually exclusive and limit highlighting to the selected field.
Interactive summaries retain the title even when the match is in the body.
Use `-p PROJECT` or `--project PROJECT` to select a project.
Without it, search uses the [current directory's project](#default-project-scope), and outside registered directories every project, including paused projects.
All task statuses and every result page are searched, independently of list caps and the box's default scope.

Queries return the five most relevant results by default.
`-n N`/`--number N` overrides `default_query_limit` from [`settings.md`](settings.md), after ranking every task in scope.

Output defaults to one identifier/title line per result on terminals and raw Markdown when redirected.
`--long` shows complete rich tasks on terminals; `--long=rich|md|json` selects a format.
`--body-lines LINES` with `--long` caps interactive rich task bodies, overriding `task_body_lines_max`; `0` keeps the complete body.
Redirected content and explicit Markdown/JSON are never body-truncated.
Terminal styling highlights visible matched characters; `NO_COLOR` disables styling while retaining terminal summaries and body caps.
JSON is always an array, including `[]` for no matches.
Text formats produce no output when no match exists.
Rich query and get headers use the inclusive projection in [`settings.md`](settings.md).

## Task landing

`pwf task land IDS --report TEXT` (`-r`) lands one session's tasks as [`task.md`](task.md#landing) describes, with the IDs as one comma-separated value like the other multiple-ID verbs.
It writes only the status line to stdout and the landing command's output to stderr.
Refusals and failures exit 1, naming whether `main` moved; a server that never answered a read before anything moved keeps the transport exit codes above.

`pwf project edit PROJECT --land off|builtin` sets a project's landing, and `--land-command COMMAND` sets its landing command, such as `--land-command 'just land'`; the two flags conflict.
Project JSON reports it as `landing`: `{"mode": "off"}`, `{"mode": "builtin"}`, or `{"mode": "command", "command": "just land"}`.

## Task changes

`pwf task watch` prints one line per task change from every client and from manual task-file edits: sequence, kind, task ID, resulting status or `-`, origin, and the sending box when known.
`--json` prints one object per line with `seq`, `task_id`, `kind`, `status`, `revision`, `origin`, `box_name`, `request_id`, and `recorded_at`.
`--after SEQ` replays retained changes after that sequence first.
The command runs until interrupted or stdout closes; a lost stream exits 69, and a pruned or future cursor exits 1.
Rerun it with `--after` set to the last printed sequence to resume.

## Task dependency flags

Task creation accepts repeatable or comma-separated `--blocked-by` values.
Task edit uses `--add-blocked-by`; pairing it with `--remove-blocked-by` replaces the collection, while removal alone clears it.
These inputs accept normalized task IDs and pasted `[[ID]]` wikilinks.
Keep parsing at the CLI boundary and pass typed `BlockedBy` values inward.

Task add and edit share `-b` for `--blocked-by` and `--add-blocked-by`, respectively, and `-t` for `--tag` and `--add-tag`, respectively.
Both commands accept `-e` for `--effort` and `-p` for `--priority`.

`pwf task add from-file FILE --project PROJECT` sends the project and absolute source path through the dedicated create-from-file RPC.
The application interactor derives the title from the final filename stem and uses the complete UTF-8 Markdown content as the verbatim task body.
The CLI does not read, interpret, or validate task content.

Do not add aliases such as `--clear-blocked-by`, `dependencies`, `parent`, or `related`.
Graph-validation errors name the target, relevant blocker IDs, and the discovered cycle path.
Task removal errors list direct dependents.

`pwf task dag [ID]` also accepts `--id ID`.
It renders a Unicode dependency graph to stdout with blocker-to-dependent arrows.
Task nodes show only their status-colored ID by default; `--with title` or `--with status` includes one additional field.
Active IDs default to cornflower blue, done IDs to lime green, cancelled IDs to pink-red, and backlogged IDs to golden yellow when terminal styling is enabled.
`--mode` accepts `blocked-by`, `blocks`, or `full` and defaults to `blocked-by`; `--status` accepts one task status or `all` and defaults to `all`; `--depth N` accepts values of at least one and is unbounded when omitted.
Missing and unavailable references are rendered as graph nodes instead of duplicated on stderr.

`pwf task dag artifact ID` sends the same request with the same query flags and prints an Excalidraw scene (`.excalidraw` JSON) of the graph, laid out left to right with blockers on the left; `-o PATH` writes the scene to `PATH` instead, replacing an existing file, and prints the path.
The query flags follow the noun: `pwf task dag --mode full artifact ID` reads `artifact` as a task ID and fails.
The same graph and settings give byte-identical output, whatever order the server returns nodes and edges in, and `NO_COLOR` or `--color` do not change it.
Task boxes take their status color as the outline and a light tint of it as the fill, the root box is rounded, and missing, unavailable, and depth-limit boxes are dashed and uncolored; [`scene.rs`](../../../crates/pwf-cli/src/task/dag/artifact/scene.rs) owns the sizes and colors, and [`layout.rs`](../../../crates/pwf-cli/src/task/dag/artifact/layout.rs) the placement.

## Task listing

Short task lists left-align identifiers in a nine-character column before the configured title separator.
Pad the plain identifier before applying color so ANSI sequences do not affect alignment.
The TUI uses the same column width with one separating space; longer note IDs remain untruncated.

`pwf task list`, `pwf ls`, and `pwf PROJECT` fold by default as [`group.md`](group.md) describes, so `-n` and the `... and N more` notice count rows.
A collapsed blocker row renders `⏵ FOO-0001  :: title (+2 blocked)`; a collapsed group row renders `⏵ release_prep (3)  FOO-0012 :: title` with its representative's unpadded identifier.
On terminals a group's chevron and bold name take its color from `pwf_models::settings::task_group_color`, shared with the TUI and Neovim.
When any row shows a fold marker, rows without one start with two spaces in its place, so identifiers align and an unrelated row never looks nested; listings without folded rows keep identifiers in the first column.
`--tree` expands every row: expanded rows start with `⏷`, groups show `⏷ name (count)` with the full path only at the top level, and members and dependents indent two columns per level; on terminals a group's members carry a `▎` stripe in its color in that space.
`--flat` restores one row per task.
`--group PATH` requires `--project` and lists that group's contents expanded.
`--long` always lists flat, conflicts with `--tree`, and its JSON entries add nullable `group`, `followup`, and `claim` fields; `task get --long=json` returns the same fields so a one-task list equals `[get]`.

Blocked tasks render faint and italic with SGR 2 and 3, including the identifier, which keeps its status or running color.
Without styling, from `NO_COLOR` or redirected output, they end with `" (blocked)"` before any running marker.
Rich `task get` and `--long` output add `Group` and `Fold` fields when present.

## Task groups

`pwf group list [PROJECT]` (alias `ls`) prints the group tree, one `name (open tasks)` line per group indented two spaces per level, or `No groups in PROJECT.`; without a project it uses the [current directory's project](#default-project-scope).
`pwf group edit PROJECT NAME` renames with `--name NEW` and moves with `--parent PARENT` or `--no-parent`, requiring at least one.
`pwf group rm PROJECT NAME` (alias `remove`) confirms with the group's path and open-task count before removing it; `--yes` skips the prompt and is required without a terminal.

`pwf task add` and `pwf task edit` accept `--group PATH`, creating missing groups along the path and printing one `Created group: PATH` line per new group after the mutation line.
`pwf task edit --no-group` removes membership.
`--followup` and `--independent` store the fold choice; they are mutually exclusive and accepted with or without blockers.

## Default project scope

The default scope is the projects the box's active mimux profile shows, in its order, which the server reports through `GetDefaultScope`; while no profile is active, or the profile shows none, it covers every active project.
`pwf scope show` prints it, and `--json` prints `{"profile": "work", "projects": ["ALP", "BET"]}`, with nulls without a profile or projects.
`pwf scope set` and `pwf scope clear` exit 1 naming `mimux profile activate` and `mimux profile projects`, which change the scope.

The current directory's project, which task lists, `pwf task query`, and `pwf group list` use without a project, is the one whose registered source or task directory most deeply contains it, active or paused, including through symlinks and through worktrees beside a checkout as [`session.md`](session.md#context) maps them.
Task lists, `pwf task list` and `pwf list`, send that project as `ListTasksRequest.project_id`, and outside registered directories send the scope as `ListTasksRequest.project_scope`.
An explicit project, including `pwf PROJECT`, and `--all` bypass both, so `--all` still lists every status and project.

## Session dispatcher

`pwf session` without task IDs, with standard input and output on a terminal, opens [the dispatcher](tui.md#session-dispatcher) to pick them; elsewhere it fails as a missing argument does, with exit 2, before connecting to the server.
The other options are where the dispatcher's choices start, which it can change before dispatching, as [the dispatcher](tui.md#session-dispatcher) describes; its command line shows what applies to the picked tasks.
It reads [the settings snapshot](settings.md#session-defaults) for those choices, so invalid settings fail it as they fail `session-options`; a session given its IDs leaves the settings to the server.
Enter there is the confirmation, so the dispatch runs as `-y` would, and `--dry-run` prints the selection's dry run instead; Esc leaves with exit 0 and no output.
[`session.md`](session.md) owns the dispatch that follows.

## Session options

`pwf session-options` prints the choices `pwf session` accepts and what a session that leaves them out uses, from the settings snapshot that [`settings.md`](settings.md#session-defaults) describes, so frontends can offer them without reading `session.toml`.
It is a root command of its own because `pwf session` reads its positional words as task IDs.
`--json` writes one object; consumers ignore fields they do not know, so adding a field is compatible:

- `snippets`: one `{id, text}` per `--with` ID, the built-in `w` first with a null `text`, then the configured snippets in ascending ID order.
- `agents`: one `{id, accounts}` per `--agent` value, `claude` then `codex`, with each agent's account names for `AGENT:ACCOUNT` in ascending order.
- `efforts`: the `--effort` values from `low` to `max`.
- `defaults`: the `agent`, `account`, `model`, and `effort` of a session given none of them; `account` and `model` are null when unset.
  `model_efforts` and `effort_fallback` give the effort for any other model: its `model_efforts` entry, else `effort_fallback`.
  The model belongs to `agent`, so a session with another agent and no `--model` leaves the model to that agent and uses `effort_fallback`.

Without `--json` it prints the same choices as aligned rows.
Invalid settings fail the command with exit 1, as other settings reads do.

## Project listing

`pwf project list` (alias `ls`) lists every registered project in ascending title order as `ID :: title`, one project per line, followed by `(paused)` or `(unmanaged)` for a project that is not active, as `mimux project list` marks them.
Only the identifier receives its configured project-state color; redirected output and `NO_COLOR` remain plain.
An empty registry produces no text rows.
`--json` returns the complete project-record array, including an empty array for an empty registry; each record's `status` is `active`, `paused`, or `unmanaged`.
The MCP `project` tool marks the same states as `[paused]` and `[unmanaged]`.

## Project removal

`pwf project remove ID` (alias `rm`) confirms with the project's status, task directory, and source, then sends `DeleteProject`; `--yes` skips the prompt and is required without a terminal.
The removal deletes the core project, its profile places and saved tabs, pwf's settings row with its groups, group members, and fold choices, and gtl's settings row with its status, in one write, and replication removes them on joined boxes too.
It prints the task directory and source checkout it kept on disk and what it dropped; [Projects](../../tasks/projects.md#pausing-and-removing) states what pwf reads afterwards.

## Task directory relocation

`pwf project edit ID --tasks PATH` moves the project's task directory and updates the registry through `RenameProject` with the current ID and title; a `RenameProject` that changes the ID is refused, since IDs are the project catalogue's, so the server stages the copy, holds the mutation guard, and keeps the old directory intact until both the registry and files commit.
Task IDs, task-file bytes, and the next task number are unchanged.
It may accompany the other `edit` flags, which apply after the move.
A destination that holds files, lies inside the current task directory, or lies inside another project's task directory is refused with exit 1 before any file changes.
Change watchers see no task changes for the move.

## Project vault configuration

Project JSON includes nullable `obsidian_vault`.
The project-add JSON payload accepts the same optional field.
`pwf project edit ID --obsidian-vault PATH` registers a root; `--clear-obsidian-vault` clears it.
These updates are independent of `--source`.
Project rename retains the configured vault.
Removal confirmation shows the resolved vault and `Deletion: moves to <trash folder>` when configured, or `Deletion: hard delete` otherwise.
