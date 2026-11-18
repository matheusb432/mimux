# User settings

The resident server owns user-settings discovery, file access, TOML decoding, and validation.
The CLI retrieves one validated settings snapshot before dispatching a task command or rendering a project or note list.
The application listing operation reads settings to resolve ordering and effective priority before filtering, sorting, capping, and pagination.

## File contract

The server reads `pwf/config.toml` below the platform configuration directory.
On Linux this resolves to `$XDG_CONFIG_HOME/pwf/config.toml`, or `~/.config/pwf/config.toml` when `XDG_CONFIG_HOME` is unset.

The TOML schema and decoding live in `crates/pwf-infra/src/user_settings.rs`; validated values and defaults live in `crates/pwf-models/src/settings.rs`.
This example shows the main settings:

```toml
default_sort_order = "priority:desc"

[colors.task]
active = "#6495ED"

[search]
model = "claude-haiku-5-5"

[task_body]
preset = "default"

[task_body.projects]
pwf = "prompt"

[task_body.presets.prompt]
sections = [
  { marker = "/g", title = "Goals", level = 3, items = "numbered" },
  { marker = "/c", title = "Context", level = 4, items = "paragraph" },
  { marker = "/n", title = "Constraints" }, # level = 2, items = "bullet"
]
```

The file, section, and individual keys are optional.
`pwf` uses validated defaults for omitted values and does not create the file.
Each configured color must use exactly `#RRGGBB` with six hexadecimal digits.
Unknown keys, malformed TOML, unsupported value types, invalid UTF-8, and invalid colors reject the settings snapshot with the file path and cause.

Each read loads the latest file contents.
Keep this behavior unless a settings-watch or cache-invalidation boundary is introduced explicitly.

## Search ranking

`default_query_limit` caps `pwf task query` after relevance ranking.
It accepts 1 through 100,000, defaults to five, and is overridden by `-n`/`--number`.
The search examines tasks across its scope, independently of transport pages and task-list defaults.
MCP search retains its own result limit.

`[search]` optionally selects semantic ranking for `pwf task query` and MCP `task_find`; [`cli.md`](cli.md) owns candidate selection and fallback.
Omitting this section uses local ranking.
The `model` setting selects Claude, with an optional `provider = "claude"`.
Model validation matches session models: trimmed, non-empty, free of control characters, and different from the reserved `default`.

OpenAI Decisions uses this alternative configuration:

```toml
[search]
provider = "openai-decisions"
api_key_file = "/absolute/path/to/openai-api-key"
```

The key file contains only the API key, optionally followed by a newline.
Its path must be absolute, without control characters; `~` and environment variables are not expanded.
The server reads the key on each search, so rotation requires no restart.
Keys remain outside the settings file and RPC snapshot.
Decisions uses `gpt-6-luna`, its supported model.
Do not combine `model` with Decisions or `api_key_file` with Claude.
Missing provider fields and unknown providers reject the settings file.
Normal tests use synthetic tasks and a local HTTP fixture; live API checks require an explicitly selected ignored test.

## Grouping proposals

`grouping_model` names the Claude model that `ProposeTaskGrouping` runs through the `claude` CLI, as [`group.md`](group.md) describes.
It is read on each proposal; Claude runs when a client requests proposals.
The value follows session model validation.

## Session defaults

The companion personal file `pwf/session.toml`, beside `config.toml`, selects session defaults:

```toml
agent = "claude" # claude | codex, optionally :ACCOUNT, such as "claude:work"
model = "opus" # concrete provider model name or alias
effort = "xhigh" # low | medium | high | xhigh | max

[model_efforts]
fable = "high" # exact resolved model name = effort, preferred over `effort`

[accounts.claude]
work = "claude-work" # account name = program on PATH or absolute path

[snippets]
g = "grill me."

[worktree.setup]
pwf = "just setup" # project ID = command started in each worktree session
```

Missing files or keys use `codex` and `high` effort, with no model override.
When no model is configured for the selected agent, omit the provider model override so the agent selects its model from its live configuration.
The configured model belongs to the configured agent, whatever its account; overriding `--agent` with another agent leaves model selection to that agent.
An explicit `--model` or `--effort` takes precedence over the respective setting.
Effort resolves after the model: `--effort`, then the `[model_efforts]` entry whose key equals the resolved model name, then `effort`.
Keys match exactly after trimming, so `fable` does not cover `claude-fable-5-2`; a session whose model is left to the agent's live configuration uses `effort`.
`[model_efforts]` keys follow model validation, its values follow `effort`, and two keys that trim to the same model reject the snapshot.
`--model default` resolves the settings just like an omitted flag; the literal `default` is rejected as a configured model.
Model names are trimmed and must be non-empty and free of control characters.
Unknown keys, agents, efforts, malformed TOML, and invalid model names reject the settings snapshot with the companion file path and cause.

`[accounts.claude]` and `[accounts.codex]` name programs that run the same agent under another account, typically wrappers that set `CLAUDE_CONFIG_DIR` or `CODEX_HOME`.
Account names follow snippet-ID rules.
Each program is trimmed and must be a command on `PATH` or an absolute path, at most 1024 characters, without control characters.
An account replaces only the program: the provider's arguments, effort mapping, model, `PWF_SESSION` agent, and claims are unchanged.
`agent = "claude:work"` makes an account the default and must name a configured account; `--agent claude:work` selects one for a session, and `--agent claude` runs the plain program even when an account is the default.
An unknown account rejects the session before confirmation and lists the agent's configured accounts.
Keep personal account programs in this companion file rather than repository configuration.

Session planning retains the resolved agent, account, optional model, and effort through confirmation and execution; [`session.md`](session.md) owns launch behavior.
`pwf session-options` lists these choices and defaults for frontends, as [`cli.md`](cli.md#session-options) describes; the settings snapshot carries account names and programs for it.
Each settings read reloads the companion file, including when `config.toml` is absent.

`[worktree.setup]` maps project IDs, compared case-insensitively, to a shell command of at most 2000 characters that `pwf session` starts in each worktree session of that project, such as `pwf = "just setup"`.
Invalid project IDs, blank commands, and unknown keys reject the settings snapshot.
[`session.md`](session.md) owns worktree and setup behavior.

`[snippets]` maps user-defined IDs to context text; no snippets are selected automatically.
`w` is built in: it starts the session in its Git worktree, so `[snippets]` rejects that ID.
IDs are case-sensitive, contain 1–64 ASCII letters, digits, hyphens, or underscores, and are independent of task IDs.
Text uses pushed-prompt validation: outer whitespace is trimmed, blank text is rejected, and each snippet is limited to 2000 Unicode characters.
Unknown IDs reject a session before confirmation or provider preparation.

`pwf session ID --with:g,r` appends `g` then `r` to any `--push-prompt` text, separated by blank lines within one session-context wrapper.
`--with:r,g` reverses their order; repeated flags such as `--with:g --with:r` concatenate their selections in argument order.
Repeating an ID repeats its text.
The equivalent `-w:g,r`, `--with g,r`, and `--with=g,r` forms are also accepted.
The complete composed context retains the 2000-character pushed-prompt limit.
Confirmation lists selected IDs; the resolved text remains fixed while confirmation is open and is never written to the task.

## Task title separator

The companion personal configuration file `pwf/titles.toml`, beside `config.toml`, controls the separator in CLI task summaries, rich task headings, mutation confirmations, and singleton session titles for both agents:

```toml
[task]
separator = " :: "
```

Missing files, tables, or keys retain ` :: `.
The string is used exactly, including spaces: `" "` renders `PWF-0001 title`, and `""` omits the separator.
Short task lists pad IDs to nine characters before applying the separator.
The setting accepts at most 32 Unicode characters and rejects control characters.
Unknown keys, malformed TOML, and invalid values reject the settings snapshot with the companion file path and cause.
Each settings read reloads both files, including when `config.toml` is absent.
The separator is presentation configuration; it does not rewrite task titles, Markdown, JSON, or compound session identities.

## Interactive task headers

`task_header_fields` in `config.toml` is an ordered, inclusive field selection for rich `pwf task get` and `pwf task query` headers:

```toml
task_header_fields = ["title", "priority", "effort", "created", "completed", "blocked_by"]
```

Only the ID is implicit.
`title` adds the title to its line; all other selected fields appear immediately below it without a blank line.
Available fields are `title`, `path`, `status`, `priority`, `effort`, `tags`, `commits`, `blocked_by`, `created`, and `completed`.
An empty array shows only the ID above the body.
Unavailable optional values are omitted; selected priority uses the configured default when the task has no explicit priority.
Unknown or repeated fields reject the settings snapshot.
Omitting the key uses `TaskHeaderFields::default` in `crates/pwf-models/src/settings/task_header.rs`.
Header selection affects rich get/query output; Markdown, JSON, and task-list projections are independent.

`task_body_lines_max` caps source lines in interactive rich output from `pwf task get` and `pwf task query --long`.
It defaults to `0`, which keeps the complete body.
`--body-lines LINES` overrides it for one command; `--body-lines 0` restores the complete body.
Blank lines within the displayed body count, while metadata and terminal wrapping do not.
A shortened body reports how many lines were omitted.
Redirected output and explicit Markdown/JSON retain complete content.

## Task body presets

A preset is an ordered, non-empty list of shorthand sections; [`task.md`](task.md) owns the rendering and append rules.
Built-in presets cannot be redefined:

- `default`: `/g` Goals, `/c` Context, `/n` Constraints, and `/d` Done When, each a level-two heading with bullet items.
- `alt`: `/g` Goals as a level-one heading with bullet items and `/c` Context as a level-two heading with paragraph items.

Preset names contain 1 to 64 ASCII letters, digits, `-`, or `_`.
Each section requires `marker` (`/` plus one ASCII letter) and `title` (trimmed, single-line, at most 128 characters), and accepts `level` from 1 through 6 (default 2) and `items` of `bullet`, `numbered`, or `paragraph` (default `bullet`).
Markers and titles must be unique within a preset, and `Report` is reserved for the completion report.
`task_body.preset` defaults to `default`.
`task_body.projects` keys are project IDs, compared case-insensitively.
An unknown preset name or any invalid preset rejects the whole settings snapshot, including list and settings reads.

## Task timestamp display

`datetime_format` controls timestamps in rich task reads and lists and the TUI preview.
It uses [Jiff strftime directives](https://docs.rs/jiff/latest/jiff/fmt/strtime/index.html), defaults to `%d/%m/%Y %H:%M` (day/month/year and a 24-hour clock), and preserves each stored numeric offset.
For example, `%Y-%m-%d %I:%M %p %:z` selects year-month-day, a 12-hour clock, AM/PM, and the offset.
Empty or unsupported patterns reject the settings snapshot with the configuration path and formatter cause.
Markdown retains stored timestamps; JSON uses the task projection.

## List defaults

`default_list_page_size` caps task lists when `--number` is omitted.
It accepts integers from 1 through 100,000 and defaults to 10.
`--number` overrides it; `--all` removes the default cap while honoring an explicit `--number`.
This setting controls the visible task count, independently of transport pagination.

`default_sort_order` accepts the same `field[:direction]` syntax as `--order`, with directions `asc` and `desc`.
Without `--order`, lists put running tasks first, other active tasks next, and remaining statuses last, using the configured order within each group before capping or pagination.
An explicit CLI order overrides both this precedence and the configured order.
Missing settings use `id:desc`.
Bare `created`, `id`, and `priority` sort descending; `project-id`, `effort`, and `title` sort ascending.
Priority descends from highest to low, and effort ascends from low to highest.
Missing effort sorts last in either direction.
Title compares text case-insensitively without changing its displayed spelling, falling back to the task ID when the title is absent.
Equal priorities, efforts, or titles use descending numeric task ID, then descending canonical ID.

`default_priority` supplies the effective priority for every unprioritized task in summary and detailed lists.
It defaults to `medium` and applies to priority filtering, sorting, and displayed metadata.
Task creation, stored frontmatter, and task reads retain absent priority until explicitly set.

These defaults apply to `pwf task list`, `pwf list`, and project shorthand such as `pwf pwf`; each accepts an explicit `--order`.
`--all` uses the same ordering across all matching tasks, then applies any explicit task cap.

The TUI also uses `default_sort_order` for its task rows and reloads it on startup, `r`/F5, project changes, and refreshes after task mutations.
It retains the server's order across pages, with notes following tasks in descending note-ID order.
Set `default_sort_order = "priority:desc"` to show highest-priority tasks first within each group.
The TUI loads at most 50 tasks, independently of `default_list_page_size`.

List cursors bind the resolved cap, order, and default priority along with the other query fields.
Changing the effective cap, order, or priority during pagination rejects the continuation token; restart the listing to read the new configuration.

## Box-local client configuration

Each box's clients read `pwf/client.toml` from the same platform configuration directory.
The server never reads it.
Each box normally runs its own server, which replicates with its peers as [`replication.md`](replication.md) describes; `socket_path` lets a box's clients use another server, such as a forward of another box's socket, and those clients then identify themselves by their own `box_name`:

```toml
socket_path = "/run/user/1000/pwf-remote/pwf.sock" # absolute; Unix only
box_name = "laptop" # 1-64 ASCII letters, digits, '-', '_', or '.'
default_project_scope = ["ALP", "BET"] # distinct project IDs; omit for every active project
```

Every key is optional.
`default_project_scope` limits `pwf task list`, `pwf list`, and terminal-UI startup outside registered directories to its projects; `pwf scope set` and `pwf scope clear` edit it in place, keeping other keys and comments.
`PWF_RUNTIME_DIR` overrides `socket_path`; without either, clients use the resident server's default endpoint.
The socket's parent directory must be owned by the current user with mode 0700.
Clients send `box_name` as `pwf-box-name` request metadata, and the server records it with each change it applies.
Unknown keys, malformed TOML, a relative `socket_path`, and an invalid `box_name` or `default_project_scope` fail the command with the file path and cause before any request is sent.
The server's own box name for replication comes from `pwf/replication.toml`, which [`replication.md`](replication.md) owns.
Each client process reads the file once at connection.

## Terminal UI keys

`pwf/keys.toml`, beside `client.toml`, rebinds the terminal UI's browsing commands and navigation.
The server never reads it; `pwf_client::key_bindings` owns its location and shape, and `pwf-tui` owns action names, key syntax, defaults, and validation:

```toml
up = ["Up", "k", "f"] # one key or a list; listing an action replaces its default keys
refresh = ["R", "F5"]
help = [] # unbinds the action
```

Keys are a single character (case-sensitive: `R` is Shift-r), or a name: `Up`, `Down`, `Left`, `Right`, `PageUp`, `PageDown`, `Home`, `End`, `Enter`, `Tab`, `Backspace`, `Delete`, `Insert`, `Space`, and `F1`–`F12`, case-insensitive.
`ctrl-`, `alt-`, and (for names only) `shift-` prefixes add modifiers, so `shift-tab` is Shift-Tab.
Esc and Ctrl-c are fixed, and chords that terminals deliver as other keys (Ctrl-i, Ctrl-m, Ctrl-[, Ctrl-h) are rejected.
The `?` guide lists every action name's purpose and current keys.
Unknown actions, invalid keys, and one key bound to two actions reject the file; the terminal UI then keeps every default and shows the cause.

## Ownership

- `pwf-models` owns validated RGB values, complete color palettes, and the immutable settings aggregate.
  Palette constructors resolve missing overrides to fixed RGB defaults; stored colors and accessors are non-optional.
- `pwf-application` owns the `UserSettingsReader` port and the settings query.
- `pwf-infra` resolves and reads the TOML file and implements the application port.
- `pwf-server` composes the adapter, maps failures to gRPC status codes, and exposes the settings operation.
- `pwf-wire` owns the protobuf contract and explicit response mapping.
- `pwf-client` owns authenticated transport for the settings operation.
- `pwf-cli` decodes one snapshot and supplies scoped colors to task, project-list, and note-list renderers.

Configured lifecycle colors apply to task identifiers and visible status labels in task lists, dependency graphs, and mutation confirmations.
Successful task mutations print one line: `<past-tense-verb> task: <id><separator><title>`, with ` :: ` as the default separator.
Repeated activation or backlogging reports `Already active task: ...` or `Already backlogged task: ...`.
The identifier uses the resulting status color; removal retains the deleted task's status color.
An all-status list omits its inline `[status]` tags when terminal styling is enabled because the identifier color carries the same information.
Plain output retains the tags.
Terminal color controls determine whether ANSI styling is emitted.

Live session claims override the task identifier color with `colors.task.running`, which defaults to tangerine orange (`#F28500`).
CLI lists also color the `(running: agent@box)` marker; rich task reads and lists color the heading identifier.
The TUI uses the same running color for unselected row identifiers, preview identifiers, and the running marker; selected rows retain the focus highlight.
It reloads the setting with its records.
Releasing the claim restores the lifecycle color on the next read or refresh.
Running is a display state and does not change the task's stored status.
Plain output retains the running marker without ANSI styling.

The optional companion file `pwf/running.toml`, beside `config.toml`, can override this one color:

```toml
color = "#F28500"
```

It takes precedence over `colors.task.running`.
Missing files or an omitted `color` retain the main setting or its default.
Each settings read reloads the companion, including when `config.toml` is absent.
Invalid colors, unknown keys, and malformed files reject the snapshot with the companion path and cause.

Project lists color only the identifier, using cornflower blue for active projects and pink-red for paused projects unless overridden.
Note lists color only the identifier, using cornflower blue for active notes and lime green for verified notes unless overridden.
A note is verified when its YAML `verified` property contains data: nonblank strings, numbers, booleans, or nonempty collections.
Absent values, YAML null, blank strings, and empty collections leave the note active.
Project JSON output remains unstyled and does not load presentation settings.
