# Browser terminal controls

## Touch selection

Holding a cell begins a selection with haptic feedback, and dragging before release extends it.
While selecting, every touch grabs the visible endpoint nearest its start and keeps the finger's offset from it, so taps and small corrections never dismiss the selection or focus the keyboard.
The selection overlay marks both endpoints and places its actions beside the selection inside the terminal viewport, so the keybar and software keyboard cannot cover them.
Only Cancel, the keybar's Escape, and a completed copy end selection mode; Escape is not sent to the program while selecting.
Holding a path selects it once the session's machine confirms it, as [terminal path resolution](activity.md#activity-and-quick-read) describes.
Show Open while the selection stays within that path; files open in the preview shelf and folders in its tree.
When xterm drops its selection, such as on input or a row-count resize, [the selection interaction](../../../crates/mimux-browser/src/views/terminal/ui/terminal_selection_interaction.rs) selects xterm's last range again.

## Shared terminal actions

[Action editing](../../../crates/mimux-browser/src/views/terminal/ui/action_form.rs), [updating](../../../crates/mimux-application/src/terminal_actions/update_terminal_action.rs), and [presentation](../../../crates/mimux-browser/src/views/terminal/terminal_actions.rs) are shared by palettes, keybars, catalogs, and pickers.
Built-in behavior is fixed; appearance and placement are editable across profiles and devices.
Updates include the observed configuration to reject stale edits.
Absent appearance uses defaults; an explicit empty label displays only the icon while preserving an accessible name.
Reset restores defaults through the same update operation.
[Key combination keys](../../../crates/mimux-models/src/terminal_action.rs) own which modifiers each key accepts; [the shared input encoder](../../../crates/mimux-wire/src/terminal/input.rs) sends a modified sequence for exactly those, and [the picker](../../../crates/mimux-browser/src/shared/ui/key_combination_picker.rs) offers only them.
The input encoder has no renderer or gRPC dependency; browser control timing and direction mapping stay in [browser input controls](../../../crates/mimux-browser/src/views/terminal/terminal_model/terminal_input.rs).
[Workspace navigation](../../../crates/mimux-browser/src/views/terminal/terminal_navigation.rs) shares project and session stepping across built-in actions and floating joysticks.
Project actions select adjacent open tabs; session actions stay within the current project, and both stop at their ends.
[Action execution](../../../crates/mimux-browser/src/views/terminal/ui/terminal_action_execution.rs) also reads whether a toggling built-in is on, such as an armed modifier or the shown [tasks sheet](../client.md#git-and-tasks-modules), which keybars and floating controls show as pressed; while the sheet shows, the floating controls dim behind a scrim that closes it, except the lit control that toggles it.

[The schema](../../../crates/mimux-infra/schema.sql) owns action definitions, placements, menu graphs, and foreign keys.
Deferred constraints require exactly one definition matching each action kind at commit.
Placements reference shared action IDs; editing a definition affects every use.

## Layouts and floating controls

[Layout state](../../../crates/mimux-browser/src/views/terminal/terminal_layouts.rs) and [the workspace](../../../crates/mimux-browser/src/views/terminal/terminal_layouts/layout_workspace.rs) own contextual editing.
Profile and project dialogs select or create a layout without leaving the parent draft; saving the parent assigns it.
The named setup chooser changes only the selected layout's keybar, menu, or controls reference.
Visited setup editors retain drafts and scroll positions; Save applies to the visible setup, and leaving checks every retained draft.
Shared-action dialogs save their definition independently of the surrounding arrangement.
The directly addressable layout workspace manages the library and application fallback; its star changes that fallback immediately.

Runtime layout resolution uses the project override, then active profile default, then required application fallback.
A project override applies in every profile; standalone terminals inherit the active profile default.
[Layout deletion](../../../crates/mimux-application/src/terminal_layouts/delete_terminal_layout.rs) clears nondefault project/profile references and invalidates both catalogs.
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
