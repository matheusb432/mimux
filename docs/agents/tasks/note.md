# Note changes

Follow [`cli.md`](cli.md) for frontend behavior and [`verification.md`](verification.md) for test scope and completion gates.

## Owners

- Note values and identifier resolution: `crates/pwf-models/src/note.rs`.
- Operations: `crates/pwf-application/src/note/{list_notes,add_note,remove_note,edit_note}.rs`.
- Application persistence capability and values: `crates/pwf-application/src/ports/project_note.rs` (`ProjectNotes`).
- Obsidian representation: `crates/pwf-infra/src/obsidian/store/project_note.rs`.
- Tonic operation calls: `crates/pwf-client/src/note.rs`; validation and status mapping: `crates/pwf-server/src/services/note.rs`.
- Parsing, request mapping, and rendering: `crates/pwf-cli/src/note.rs`; root help: `crates/pwf-cli/src/command.rs`.

## Contracts

- The CLI accepts only project IDs and checks active-project eligibility before sending note requests.
- Application note operations load active projects by `ProjectId` through `project::get_active_project::execute` and resolve note IDs through `NoteSelector`.
- Construct note values before calling an operation.
  Titles are normalized, non-empty, and at most 200 Unicode characters.
  Creation content is optional; supplied Markdown content is trimmed and non-empty.
  Content supplied to an edit remains non-empty.
- Use `{PREFIX}-NOTE-NNNN`, `type: note`, and no `status:` field.
- Render the title, content, and optional domain, tags, sources, and verification fields in the Obsidian adapter.
- Treat note edits as presence-sensitive patches.
  Omitted fields remain byte-stable; scalar clears and collection removals require explicit operations.
  Collection additions append unless paired with the matching plural removal operation.
- List the first H1 as the title, with the first non-empty body line as the compatibility fallback.
- Carry verification presence through note listings and select `[colors.note].active` or `[colors.note].verified` for the identifier; see [`settings.md`](settings.md) for YAML value semantics and color defaults.
- A title update preserves every other note byte.
- Obsidian Markdown edits retain the exact bytes observed at open time.
  Saving stages an atomic replacement and rejects an external byte change before publication.
  Note deletion retains the content revision from preflight and validates it after confirmation; changed or removed notes return `ABORTED`.
  Task, note, and project-rename writers share the server mutation guard, which is released while confirmation waits.
- Resolve note-removal preflight data before prompting.
  Interactive removal defaults to No, and non-interactive callers must pass `--yes`.
- Note CRUD does not read or update generated project snapshots; see [`task.md`](task.md) for optional snapshot refresh.
- Keep `ProjectNotes` limited to project-note CRUD.
  Task Markdown belongs to the task `TaskVault` capability even when one concrete Obsidian adapter implements both traits.

Use `testing::InMemoryStore` for operation policy and `project_note.rs` for representation.
Reserve binary coverage for distinct process behavior.
