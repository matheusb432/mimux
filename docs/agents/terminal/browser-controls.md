# Browser terminal controls

## Touch selection

Holding a cell begins a selection with haptic feedback, and dragging before release extends it.
While selecting, every touch grabs the visible endpoint nearest its start and keeps the finger's offset from it, so taps and small corrections never dismiss the selection or focus the keyboard.
The selection overlay marks both endpoints and places its actions beside the selection inside the terminal viewport, so the keybar and software keyboard cannot cover them.
Only Cancel, the keybar's Escape, and a completed copy end selection mode; Escape is not sent to the program while selecting.
Holding a path selects it once the session's machine confirms it, as [terminal path resolution](activity.md#activity-and-quick-read) describes.
Show Open while the selection stays within that path; files open in the preview shelf and folders in its tree.
When xterm drops its selection, such as on input or a row-count resize, [the selection interaction](../../../crates/mimux-browser/src/views/terminal/ui/terminal_selection_interaction.rs) selects xterm's last range again.

## Software keyboard

The terminal takes keyboard input through xterm's focused helper textarea, which keeps the system keyboard's layouts, dictation, dead keys, and IME composition.
[The textarea adapter](../../../crates/mimux-browser/src/views/terminal/terminal_runtime/terminal_renderer/xterm_renderer/textarea_input.rs) keeps a zero-width space in the textarea, so a software keyboard always has a character to delete, and sends one Backspace for each backward deletion outside composition; the keyboard owns repeat timing, so holding Delete repeats for as long as it produces deletion events.
It restores the placeholder before xterm's delayed keyCode 229 reader could send the same deletion again, leaves an unmodified Backspace keydown to native editing so it is not sent twice, and leaves deletions during composition to the IME; Backspace with a modifier stays with xterm.

On an iPhone, Safari and the installed PWA show WebKit's Previous, Next, and Done bar above the software keyboard while the textarea has focus.
WebKit chooses it from the focused element's type, outside the page, and no HTML, CSS, JavaScript, manifest, or iPhone setting hides it alone; `inputmode="none"`, a `contenteditable` element, or an in-page keyboard would also give up the native input path, so the client accepts the bar.
A native iOS shell could remove it by returning `nil` from a `WKWebView` subclass's `inputAccessoryView`, which removes it for every field in that view.

## Shared terminal actions

[Action editing](../../../crates/mimux-browser/src/views/terminal/ui/action_form.rs), [updating](../../../crates/mimux-application/src/terminal_actions/update_terminal_action.rs), and [presentation](../../../crates/mimux-browser/src/views/terminal/terminal_actions.rs) are shared by palettes, keybars, catalogs, and pickers.
Built-in behavior is fixed; appearance and placement are editable across profiles and devices.
Updates include the observed configuration to reject stale edits.
An action uses the default appearance when none is set. An explicitly empty label leaves the icon visible and preserves the accessible name.
Reset restores defaults through the same update operation.
[Key combination keys](../../../crates/mimux-models/src/terminal_action.rs) own which modifiers each key accepts; [the shared input encoder](../../../crates/mimux-wire/src/terminal/input.rs) sends a modified sequence for exactly those, and [the picker](../../../crates/mimux-browser/src/shared/ui/key_combination_picker.rs) offers only them.
The input encoder has no renderer or gRPC dependency; browser control timing and direction mapping stay in [browser input controls](../../../crates/mimux-browser/src/views/terminal/terminal_model/terminal_input.rs).
[Workspace navigation](../../../crates/mimux-browser/src/views/terminal/terminal_navigation.rs) shares project and session stepping across built-in actions and floating joysticks.
Project actions select adjacent open tabs; session actions stay within the current project, and both stop at their ends.
[Action execution](../../../crates/mimux-browser/src/views/terminal/ui/terminal_action_execution.rs) also reads whether a toggling built-in is on, such as an armed modifier, the shown [tasks sheet](../client.md#git-and-tasks-modules), or the shown [tool companion](#tool-companions), which keybars and floating controls show as pressed; while the sheet shows, the floating controls dim behind a scrim that closes it, except the lit control that toggles it.

A server newer than the app can list actions, menu entries, widgets, or opacities this build does not know.
[The list response decoders](../../../crates/mimux-wire/src/grpc/unknown_kinds.rs) and [their control counterparts](../../../crates/mimux-wire/src/grpc/terminal_controls.rs) set such an entry aside and keep the rest of the list, while the decoders the server runs on requests keep rejecting it.
Keybars and the command menu omit unsupported actions. The menu also hides submenus left empty. A floating control for an unsupported action appears disabled with the action's label and icon or a generic fallback, plus a note that it needs a newer app.
Controls of an unknown widget are left out, and a control whose appearance this build cannot read uses its default opacity.
The keybar editor keeps an unsupported action's place when it saves; the menu and controls responses record that they left entries out, and their editors then refuse to save and ask for an app update, since saving would delete those entries.

[The schema](../../../crates/mimux-infra/schema.sql) owns action definitions, placements, menu graphs, and foreign keys.
Deferred constraints require exactly one definition matching each action kind at commit.
Placements reference shared action IDs; editing a definition affects every use.

## Tool companions

The pwf and gtl actions show the shown session's [companion](tabs.md) for that tool in the session's own tab, as Alt+w shows its scratch: [action execution](../../../crates/mimux-browser/src/views/terminal/ui/terminal_action_execution.rs) asks `EnsureTerminalToolSession` in [the session RPCs](../../../crates/mimux-wire/proto/mimux/v1/terminal_session_service.proto), which own the companion's name, the machine it runs on, and the command that starts the tool when it is not in front, and once it answers, while the session is still shown, sends the stream a show frame for the companion.
Use the same action to return to the session. Quitting the tool closes the companion and returns to the session too. The drawer omits companions, and the URL continues to identify the session. Reloading opens the session.
The action appears pressed while its companion is visible, is disabled without a project, and ignores taps while the request is in flight. A failed request shows the server's reason in a toast.
Companions need herdr-core, whose attachments show them; on tmux and the direct shell the request fails with that reason.

While a tool's companion shows, or while pwf or gtl is in front of the shown session itself, as [activity frames](activity.md#activity-and-quick-read) report, the controls show that tool's layout, and they return to the session's own layout when the session shows again or the tool exits, with the terminal left mounted.
Each tool has one layout, used in every project, which the Tools dialog of [the layout workspace](../../../crates/mimux-browser/src/views/terminal/terminal_layouts/layout_workspace/tool_layouts.rs) chooses or clears; tool layout choices replicate between boxes as the other layout records do.
[The tool layouts migration](../../../crates/mimux-migrator/migrations/0024_terminal_tool_layouts.sql) seeds a pwf and a gtl layout whose keybar starts with the tool's own action and whose other keys send the tool's default keys as editable key combinations; a key rebound in the tool's own settings is not followed.
[The tool launchers migration](../../../crates/mimux-migrator/migrations/0025_terminal_tool_launchers.sql) gives each place of a custom action that types a tool's launch command and submits it, such as `pwf tui`, to that tool's action, in the same floating position of each keyboard variant, keybar slot, or menu entry, and removes the custom action once nothing places it; layouts without such a button gain nothing.
The migration preserves the replica version of each keybar, menu, and arrangement it changes. Both boxes produce the same value at that version, and an edit made after either box migrates takes precedence.

## Layouts and floating controls

[The Mobile layout](../../phone-controls.md#set-up-the-controls) is seeded by the [mobile layout migration](../../../crates/mimux-migrator/migrations/0031_mobile_terminal_layout.sql). [First start](../../../crates/mimux-server/src/process_root/first_run.rs) selects it for a fresh herdr-core setup. Upgrades preserve the current layout selection.

[Layout state](../../../crates/mimux-browser/src/views/terminal/terminal_layouts.rs) and [the workspace](../../../crates/mimux-browser/src/views/terminal/terminal_layouts/layout_workspace.rs) own contextual editing.
Profile and project dialogs select or create a layout without leaving the parent draft; saving the parent assigns it.
The named setup chooser changes only the selected layout's keybar, menu, or controls reference.
Visited setup editors retain drafts and scroll positions; Save applies to the visible setup, and leaving checks every retained draft.
Shared-action dialogs save their definition independently of the surrounding arrangement.
The directly addressable layout workspace manages the library and application fallback; its star changes that fallback immediately.

Runtime layout resolution uses the layout of the [tool](#tool-companions) whose companion shows or that is in front of the shown session, then the project override, then active profile default, then required application fallback; [the layout catalog](../../../crates/mimux-models/src/terminal_layout.rs) owns that order and skips a choice it does not list.
A project override applies in every profile and a tool's layout in every project, which cannot override it; standalone terminals inherit the active profile default.
[Layout deletion](../../../crates/mimux-application/src/terminal_layouts/delete_terminal_layout.rs) clears nondefault project, profile, and tool references and invalidates both catalogs.
Referenced menus, keybars, controls, and the fallback cannot be deleted.
Editing a shared setup affects every referencing layout; profile creation/deletion does not create/remove setups.

[The controls model](../../../crates/mimux-models/src/terminal_controls.rs) owns membership limits, reference frames, footprints, snapping, collision rejection, and viewport projection.
[The client](../../../crates/mimux-browser/src/views/terminal/terminal_controls.rs) dispatches shared actions and selects the keyboard variant from viewport tracking.
Runtime and editor use the same projection, keeping edge placements at their edges and overflow reachable independently of the command-menu widget.
Runtime resize must not alter saved coordinates.
Project and session navigation widgets use the [shared joystick](../../../crates/mimux-browser/src/shared/ui/joystick.rs) on its horizontal axis; keyboard arrows retain both axes.
Each joystick gesture owns its animation loop; a rapid restart must retire the previous loop before it can emit again.

[The editor](../../../crates/mimux-browser/src/views/terminal/terminal_layouts/controls.rs) keeps separate hidden/shown keyboard membership and coordinates, saved atomically with revision checks.
Restore positions changes only the active draft variant and preserves actions.
Measure the terminal area with shared safe-area, tab, and keybar [tokens](../../../crates/mimux-browser/src/app/styles/tokens.scss) independently of editor panels.
Full-size and fitted previews share logical coordinates; keyboard calibration uses settled VisualViewport insets and stores reference frames on Save.
Keep command-menu and quick-read surfaces mounted independently of movable triggers so keyboard changes do not dismiss content.
