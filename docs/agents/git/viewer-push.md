# Viewer push

Read this when changing Push in a diff or Projects, confirmation, command construction, or execution.
The application contract lives in `crates/gtl-application/src/viewer/push.rs`; the frozen viewer presents it.

Push is available in the Commits heading, the active tab menu, and the floating review dock.
Ctrl+Enter pushes the active diff; on macOS its default is Command+Enter.
`[keybindings].push_diff` overrides that chord and participates in keybinding conflict validation.
Tooltips and accessible shortcut hints follow the configured binding.
The shortcut uses the same availability, confirmation, and operation tracking as clicking Push; it ignores composition, editable fields, open dialogs, and held-key repeats.
Hiding the dock keeps the push shortcut available; confirmation then centers because its trigger is hidden.
Eligibility follows the selected commit; snapshot status follows the newest commit in its saved range.
Both are checked against the current upstream and refreshed after viewer pushes.
One background query supplies the dock, commit panel, menu, and shortcut after the tab's first paint.
Tab activation and diff rows do not wait for this query; discard results whose view, server, or push-refresh identity no longer matches.
A diff targets its selected commit, or the newest displayed commit.
Projects captures the current branch tip; the terminal Projects screen captures it the same way under the pager's confirmation preference.
The terminal pager sends the checkout from its snapshot and the selected commit or newest listed commit. As with a diff push, preparation and execution can reject the request with `CheckoutChanged` or `CommitRemoved`.
Preparation resolves the configured upstream and creates a server-owned operation with an exact SHA and destination ref.
Dirty files are allowed and counted in the preview; viewer push never stages, commits, forces, mirrors, or pushes tags.

The compact confirmation opens beside its Push trigger, with the reviewed project, branch destination, commit count, and short SHA visible.
Details & command expands the full repository, upstream, SHA, exact server-built command, copy action, and typed argument help.
Focus starts on the highlighted confirmation button so Enter confirms. Escape cancels and returns focus to the Push trigger.
Expanding details keeps the actions fixed beside the trigger; small viewports scroll the details and retain the actions.
Settings → Git offers No confirmation on push in the viewer, off by default.
Its independent `[viewer_push].confirm` key defaults to `true`; disabling confirmation applies to every viewer push, including unregistered repositories.
The project settings popover also offers an opt-out for that project, off by default.
Opted-in project names are stored in `viewer_push_no_confirmation_projects` in `config.toml` and bypass confirmation even when the global viewer preference requires it.
The CLI checkbox is No confirmation on push in the CLI; `[push].confirm = true` requires confirmation.
The terminal pager checkbox is No confirmation on push in the terminal pager; `[tui_push].confirm` defaults to `true`.
Each preference governs only its own client: CLI and pager preferences never bypass viewer confirmation, and neither the CLI nor viewer preferences nor project opt-outs bypass pager confirmation.
Confirmation opt-outs execute the server-validated plan without opening the dialog.
Use the server's typed command-argument metadata for help; do not parse display text.
The server decides whether the remote supports `--atomic`.
Keep command preview and execution arguments from the same plan.

Before execution, recheck branch, upstream, push URL, and selected SHA ancestry.
Confirmed operations execute in server order per repository and survive client navigation or disconnect.
If the result is unknown, query the same operation ID instead of starting another push.
A replacement server invalidates old IDs.

Present typed refusals and external Git diagnostics separately.
Completion refreshes project status and updates the repository's live tabs; other tabs keep their snapshots.
Verify application push tests and server service tests.
