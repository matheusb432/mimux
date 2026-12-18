# Task bodies

Use `--body` to supply Markdown directly, with the title separate from the body.
Without `--body`, task creation continues to accept shorthand and render the project's configured sections.

| Operation | Command |
| -- | -- |
| Create from Markdown | `pwf task add PROJECT "Title" --body "$body"` |
| Replace the body | `pwf task edit ID --body "$body"` |
| Replace the title and body | `pwf task edit ID --title "New title" --body "$body"` |
| Clear the body | `pwf task edit ID --body ''` |
| Create an empty draft | `pwf task add PROJECT "Title" --body ''` |

With `--body`, the words after the project argument (ID or name) become the task title.
Slash characters and section markers in that title are literal text.
Titles still use the usual whitespace normalization and 200-character limit, and a blank title is rejected.

On editing, `--body` replaces the complete Markdown body and keeps the existing title unless `--title` is supplied.
Other metadata remains unchanged unless its edit flags are also supplied.
Omitting `--body` leaves the body unchanged; supplying an empty string clears it.
Tasks are created active, and editing accepts active or backlogged tasks.

## Multiline Markdown

Quote the body so the shell passes it as one argument.
For example, this Bash command stores the headings, list, link, slash characters, and final newline as written:

```bash
body='## Goals

- Preserve Markdown in [src/task.rs](src/task.rs).
- Keep /g and /c as literal text.

## Done When

- The stored body matches the supplied Markdown.
'
pwf task add PWF "Preserve task Markdown" --body "$body" --tag cli
pwf task edit PWF-0001 --body "$body"
```

`--body` preserves every byte in the supplied UTF-8 argument, including leading and trailing whitespace and line endings.
It does not parse shorthand, infer a title from a heading, or apply a task-body preset.
PWF manages the task's frontmatter separately; a YAML block inside the supplied body stays body text.

To supply a file through the shell, use `--body "$(cat draft.md)"`.
Shell command substitution removes trailing newlines before PWF receives the argument.
To create a task and preserve the whole file, use `pwf task add from-file draft.md --project PWF`. The filename without its extension becomes the title.

## Shorthand edits

`--body` conflicts with `--replace-body` and `--append-body` because those flags parse shorthand.
Choose one body format per command:

```bash
pwf task add PWF "Preserve task Markdown / keep headings /d tests pass"
pwf task edit PWF-0001 --replace-body "New title / new goal /d tests pass"
pwf task edit PWF-0001 --append-body "another goal /c more context"
pwf task sections PWF
```

`--replace-body` replaces both the title and body using shorthand.
`--append-body` adds items to the configured sections and can be combined with `--title`.
`task sections` describes the project's current section markers and layout.
