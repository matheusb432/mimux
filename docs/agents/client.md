# Client work

Read the [Leptos skill](../../.agents/skills/leptos-client/SKILL.md) before changing client code; it owns framework mechanics.
This guide covers source layout, navigation, and shared product UI.

## Source ownership

The dependency direction is `app -> views -> shared`.

- `app` owns providers, routing, persistent navigation, global styles, and application-lifetime browser resources.
- `views/<feature>` owns route views, components, state, API operations, browser adapters, and that feature's settings.
- `shared` owns domain-free UI and browser infrastructure.
- `views/settings` owns global settings and settings navigation.

A feature directory may contain reusable product code without owning a route.
Keep browser APIs and resource lifetimes in component shells and decisions pure and host-testable.
Features may consume another feature's reusable modules through their defining paths.
Keep those modules independent of consuming screens and private state.
Pass navigation and actions through callbacks; do not import the caller or `app` upward.
Do not add separate `entities`, `features`, or `widgets` layers.

[Computer selection](../../crates/mimux-browser/src/views/connections/computers.rs) chooses the computer the client calls before the application mounts, through [the launch gate](../../crates/mimux-browser/src/views/connections/computer_launch.rs); [the reachability monitor](../../crates/mimux-browser/src/views/connections/computer_monitor.rs) reloads on another computer after an outage.
Keep failover decisions in [the pure policy](../../crates/mimux-browser/src/views/connections/computer_failover.rs); [When a computer is off](../connections.md#when-a-computer-is-off) describes the user-facing contract.
Switching computers reloads the page, because the client, query caches, and stream session belong to one computer.

[The service worker](../../crates/mimux-browser/pwa/sw.js) falls back to the newest shell the server returned, so a failed or slow launch cannot start an older deployment.
A window started from that fallback reloads once the server returns a different shell.
Service-worker activation finishes after cache cleanup; it must not await page navigation, whose fetches wait for activation.

## Stylesheets

[The SCSS entrypoint](../../crates/mimux-browser/src/app/styles/app.scss) and its assembly modules own stylesheet ordering; the base reset, theme tokens, and shared motion stay central.
Place component styles beside their Rust owner with the same filename stem; closely related components may share their owner's stylesheet.
Keep the static document styles beside [the HTML shell](../../crates/mimux-browser/index.scss).
Colocated styles expose explicit Sass mixins, which the assembly modules include in cascade order within the owning layer.
Use semantic component and element classes in Rust markup, with data or ARIA attributes for states.
Keep related declarations together and nest state selectors and media queries in their owning component rule.
Use [shared mixins](../../crates/mimux-browser/src/shared/styles/_mixins.scss) for repeated styling behavior; do not add utility class catalogs or utility-string interpreters.
These are ordinary SCSS modules; reserve `.module.scss` for a build that implements CSS Modules.
The `components` layer owns shared controls; `compositions` owns their feature-specific layout and presentation overrides.
[The native stylesheet compiler](../../xtask/src/verbs/styles.rs) builds the generated CSS consumed by both [the application](../../crates/mimux-browser/Trunk.toml) and [the component gallery](../../crates/mimux-browser/dev/Trunk.toml).
Generated output stays outside source watchers, and identical output preserves its timestamp.
Trunk's selected profile controls expanded development output or compressed release output with browser compatibility fallbacks.

## Modules

Use sibling module roots: `foo.rs` declares children from `foo/` with the narrowest useful visibility.
Do not add `mod.rs`.
Prefer qualified defining-module paths; reserve re-export facades for deliberate cohesive APIs.
Name routable components `XView` and place them in `x_view.rs` under the owning feature.

## Workspace navigation

[Workspace routes](../../crates/mimux-browser/src/app/workspace_route.rs) own project, context-slot, section, and query values.
Share their constants across declarations, parsing, and URL construction.
Keep fixed section parsing in `const fn`; slot numbers, project validation, and URL decoding run at runtime.
The Project section uses the `settings` route segment.

[Project workspace](../../crates/mimux-browser/src/app/project_workspace.rs) retains each context's selected section and Files state while project settings and referenced layouts remain shared.
Section changes retain terminal runtimes and file locations.
[Workspace resume](../../crates/mimux-browser/src/app/workspace_resume.rs) restores the previous project's Terminal or Files section unless the user returned Home.

[Session navigation](../../crates/mimux-browser/src/views/terminal/terminal_navigation.rs) owns horizontal destinations; [rail gestures](../../crates/mimux-browser/src/views/terminal/terminal_rail_gesture.rs) and [scrub feedback](../../crates/mimux-browser/src/shared/ui/tab_rail/scrub.rs) own gesture lifecycle and feedback.
Content swipes and navigation controls select the adjacent running session within open projects in rail order without wrapping, including closed session tabs, crossing project boundaries after the last or before the first running session of an open project; until the session listing arrives they step through open sessions.
Content stays stationary until release; feedback previews the destination in the rail without mounting its view.
Content swipes and rail drags skip closed projects; tapping a closed project tab reopens it.
With swipe preview disabled, content swipes still select one adjacent running session, while rail gestures only scroll.
Holding a gesture must not navigate or recenter.
Activation centers the tab once; later manual scrolling stays under user control until another activation.
Pending indicators keep fixed geometry and map progress linearly to opacity, with one active underline or session segment.
Home remains fixed beside the scrolling rail.

[The drawer](../../crates/mimux-browser/src/views/terminal/ui/terminal_tabs/drawer.rs) overlays content without reducing terminal height and exposes context and section selection through its chevron handle.
Holding a context opens its action menu; deletion requires choosing Delete, and tapping another context dismisses the menu.
Standalone sessions expose terminal controls only.
System settings exposes [Low bandwidth](../../crates/mimux-browser/src/views/terminal/terminal_bandwidth_setting.rs) as a [saved browser preference](../../crates/mimux-browser/src/views/settings/terminal_bandwidth_preference.rs) for all current and future terminal sessions on this device.
[Server-scoped settings](../../crates/mimux-browser/src/views/settings/system_settings.rs) follow the server's settings stream while the page is visible, so changes from another client apply without a reload.
The settings owner applies stream snapshots and generation-checked fallback reads; save handlers request reconciliation without replacing the shared snapshot with their responses.
[Catalog changes](../../crates/mimux-browser/src/app/catalog_changes.rs) follow the server's catalog stream while the page is visible and invalidate the cached profile, project, and terminal configuration queries each update names, so another client's changes apply without a reload.
Each opening names every catalog, covering changes made while the page was hidden or disconnected.
[Push registration](../../crates/mimux-browser/src/views/settings/push_device.rs) bounds its service-worker readiness wait and resolves unavailable readiness through the existing browser fallback.

## Profile and project management

[The picker](../../crates/mimux-browser/src/views/terminal/terminal_picker_view.rs) owns Home's profile switching, profile creation, Manage profile, Projects, Browse files, and Other sessions entries.
[The agents summary row](../../crates/mimux-browser/src/views/agents/agents_summary_row.rs) leads Home to the Agents screen, which [the agent status specification](../planning/specs/MUX-0290-agent-status.md#phone) describes.
Manage profile combines layout selection and project membership; appearance and details expand in place.
Projects opens the catalog for creation, editing, and deletion.
The Profiles overview route redirects to Home.

## Headers and controls

Use [PageTitle](../../crates/mimux-browser/src/shared/ui/page_title.rs), including through [AppBar](../../crates/mimux-browser/src/shared/ui/app_bar.rs), for headings.
Generic titles lead with text; leading icons identify a project or profile.
Use `PageTitleHelp` for concise guidance with the unframed help icon and a full touch target.

Keep selection and favorite indicators mounted so updates do not move adjacent content.
Use [ColorInput](../../crates/mimux-browser/src/shared/ui/color_input.rs) for custom colors.
It owns the spectrum dialog, keyboard sliders, hex entry, and per-frame update batching.
Keep appearance previews mounted and update their color styles without rebuilding icons.
Use [StarIndicator](../../crates/mimux-browser/src/shared/ui/star_indicator.rs) for favorites.
Display saved setup titles verbatim; field labels identify keybars and menus without title suffixes.
The keybar uses swipe scrolling and full-height keys.
Command-palette actions use round icon controls, with Close or Back in the center.

## Zoom

[The HTML shell](../../crates/mimux-browser/index.html) and [its document styles](../../crates/mimux-browser/index.scss) disable browser page zoom, which would break the fixed-height layout and keyboard tracking.
Content that benefits from magnification zooms inside its own scroller through [shared zoom gestures](../../crates/mimux-browser/src/shared/zoom.rs), so closing it cannot leave the app zoomed.

## Dialogs

Use [DialogModal, DialogSheet, or ConfirmationDialogContent](../../crates/mimux-browser/src/shared/ui/dialog.rs) for the shared native dialog surface.
They provide the header, scrolling body, fixed actions, motion, and focus handling.
Supply the header X's localized `close_label`; `on_close` performs cleanup after the closing animation, including programmatic closes.
`close_disabled` blocks X, Escape, and backdrop dismissal while work is pending.
The app-level `DialogNotificationProvider` keeps toasts inside the active modal.

Place actions in a direct `<DialogActions slot:actions>` child as [IconButton](../../crates/mimux-browser/src/shared/ui/icon_button.rs) controls.
Confirmation and save actions are icon-only, with localized accessible labels and fixed geometry across idle, pending, and saved states.
Use `LuSave` for saving, `aria_busy` during submission, and `IconButtonTone::Danger` for destructive actions.
Dismiss through X, Escape, or the backdrop; do not add a second Cancel footer action.
Use `form_id` to associate a fixed submit action with a body form.

Dialog content stays mounted between openings.
Initialize drafts on opening when cancellation must discard edits.
Long pickers and forms use the expanded surface with loading, empty, and error states for asynchronous content.
[BottomShelf](../../crates/mimux-browser/src/shared/ui/bottom_shelf.rs) shares the modal layer for file previews and retains its drag gesture and header selector.

## Guided tours

[GuidedTour](../../crates/mimux-browser/src/shared/ui/guided_tour.rs) owns the overlay; views own their tour and anchor constants.
Start one short tour from the screen title's help icon and fold title help into its first step.
Pass it through `guide` on `AppBar` or `PageTitle`, leaving trailing slots for daily actions.
Routed settings use `RoutedAppBarConfig::with_guide`; the project drawer uses the active section's guide.
Tabbed screens pass a memo of the selected tab's tour.

Set targets' `data-tour` attributes from `GuidedTourAnchor` values.
The first rendered match receives the spotlight; missing targets center the card, so copy must work without a spotlight.
Anchor scrolling tab-rail containers to avoid moving the rail when revealing a target.
Read seen tours once when the control mounts and localize steps on starting.
Mount the dialog, listeners, effects, and timers only while the tour runs.

## Verification

Use [Verification](verification.md#client-and-browser-changes) for stories and served-browser checks.
