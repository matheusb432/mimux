# Client work

Read `.agents/skills/leptos-client/SKILL.md` before writing, reviewing, debugging, or testing the Leptos client. The skill owns framework mechanics; this document owns repository slice boundaries.

## Slice ownership

The dependency direction is `app -> views -> shared`.

- `app` composes providers, routes, persistent navigation, global styles, and application-lifetime browser resources.
- `views/<feature>` owns the feature's route views, components, state, API operations, and browser adapters.
- `shared` owns domain-free presentation and browser infrastructure.

Keep Files, Profiles, Projects, and Terminal code in their respective feature directories, including their settings screens.
`views/settings` owns application settings navigation and global system settings.
Feature directories may contain reusable product code without owning a route.
Do not introduce a separate `entities`, `features`, or `widgets` layer.

Features may import another feature's reusable API operations, values, or components through their defining modules.
Keep component state private to its owner; shared feature code must not depend on its consuming screens or their state.
Pass actions and navigation through callbacks instead of importing the caller or `app`.
The app router owns route paths, and `app` composes providers at the required lifetime.

## Workspace navigation

Project workspace URLs identify the project, a stable context slot (1 through 3), and Terminal, Files, or Project (the existing `settings` route).
Keep route segments, parameter names, and query keys in constants shared by route declarations, parsing, and URL construction.
Use `const fn` for parsing fixed slot and section values; project validation and URL decoding remain runtime operations.

Each context retains its own selected view and Files state. Project settings and
referenced layouts remain shared configuration.
Horizontal content swipes select the adjacent existing context, then the next open project tab in that direction at the boundary, without wrapping.
Content swipes and rail drags skip closed project tabs, which remain in the rail and reopen when tapped.
Content stays stationary until release.
With swipe preview enabled, content swipes preview the destination in the rail, and rail drags preview an open project in the drag direction and select it only on pointer release.
A pause while holding must neither navigate nor recenter.
With swipe preview disabled, content swipes still select one adjacent context or open project.
Rail swipes only scroll the rail
and do not change the active tab. Activating a tab by swipe or tap centers it
once; subsequent manual rail scrolling stays under user control until another
activation. Pending underlines keep their geometry fixed and map gesture
progress linearly to opacity, with exactly one selection underline or session
segment visible at a time and without mounting destination views.
The drawer exposes context selection through a compact chevron handle that overlays the content.
Home stays beside the scrolling project rail so it remains reachable after manual scrolling.

## Modules

Modules with children use sibling module roots: `foo.rs` declares modules from `foo/` with the narrowest useful visibility.
In this application, prefer qualified paths to defining modules because forwarding hides ownership and burdens maintenance.
Reserve re-export facades for deliberate cohesive APIs, especially downstream-facing library APIs.
Do not add `mod.rs` or depend upward.
Routable components use the name `XView` and live in `x_view.rs` under the owning feature.

## Browser boundary

Keep browser APIs and resource lifecycles in component shells. Keep decisions pure and host-testable. Deserialize wire responses at the boundary and convert them to available validated model types before product logic uses them.

Follow [Verification](verification.md) for host, browser, and served-artifact checks.

## UI verification

Keep E2E coverage to a few happy-path journeys through the served application.
Each journey must complete one user goal through public UI actions and assert its visible outcome.
Compose related steps into an existing lifecycle journey before adding another test.
Before adding an E2E test, identify the uncovered user goal and explain why a cheaper boundary cannot verify it.

Do not create E2E tests for individual controls, validation, cancellation branches, errors, reconnect, transport state, or presentation variants.
Keep decisions in unit tests and persistence, API, protocol, and recovery behavior at the smallest integration boundary that owns them.
Use focused browser contracts only for behavior that requires a real browser, such as focus, layout, or renderer lifecycle.
Keep those contracts separate from user journeys and avoid duplicate viewport tours.

Stop a journey once its public outcome is proved.
Do not add assertions about CSS classes, pixel dimensions, colors, incidental copy, internal state, transport counts, or storage representations for extra confidence.

For a dev-story review, implement the shape in `crates/mimux-browser/dev/stories` and inspect the rendered mobile and desktop states, including keyboard use, overflow, pending work, and errors.
Use this focused visual review to iterate; adding or expanding production E2E coverage is outside the story-review stage.
Complete the root formatting, static, and host-test gates before finishing.

## Profile and project management

Home owns profile switching and creation through its profile picker.
Manage profile shows the terminal layout and project membership together; appearance and details expand in place.
Home's Projects entry opens the catalog for project creation, editing, and deletion.
The retired Profiles overview redirects to Home.

## Page headers and selection

Use `PageTitle` for page headings, including through `AppBar`. Generic page titles use text first; reserve leading icons for an actual project or profile. Use `PageTitleHelp` for concise guidance with the small unframed help icon and a full touch target.

Keep selection and favorite indicators mounted so state changes do not move labels, buttons, or adjacent content. Use `StarIndicator` for the fixed star and its fill transition. Show saved setup titles verbatim; use field labels to identify keybars and menus instead of appending type suffixes.

The terminal keybar keeps swipe scrolling and full-height keys without a dedicated scroll button.
Command-palette actions remain round icon controls; the center shows Close or Back.

## Dialogs

Use the shared native dialog surface through `DialogModal`, `DialogSheet`, or `ConfirmationDialogContent`. All three share the same header, scrollable body, fixed actions, motion, and focus behavior. Supply the header X label through `close_label`. `on_close` runs cleanup after the closing animation, including programmatic closes; `close_disabled` blocks X, Escape, and backdrop dismissal during pending work. The app's `DialogNotificationProvider` keeps toasts inside the active modal so they remain readable and interactive.

Place confirm, copy, and destructive actions in a direct `<DialogActions slot:actions>` child of the dialog as `IconButton` controls.
Keep confirmation and save controls icon-only, with localized accessible labels and fixed geometry while idle, pending, or saved.
Dismiss through the header X, Escape, or backdrop; do not add a second Cancel action to the footer.
The slot stays outside the scrolling body; use `form_id` on submit buttons to associate them with a body form.
Save actions use `LuSave`.
Use `aria_busy` during submission and `IconButtonTone::Danger` for destructive actions.

Dialog content stays mounted between openings. Initialize a fresh draft when opening when the feature requires cancellation to discard edits. Keep long pickers and form flows in the expanded surface, and give asynchronous content its own loading, empty, and error states. `BottomShelf` uses the same modal layer for file previews and retains its drag gesture and header selector.

## Guided tours

Give each screen at most one short tour, started from the help icon beside its title.
Pass it through `guide` on `AppBar` or `PageTitle` so trailing header slots stay for daily actions.
A screen with a tour folds its title help into the tour's first step.
Keep the tour within that screen.
Declare `GuidedTour` and `GuidedTourAnchor` constants beside the owning view and set each target's `data-tour` attribute to its anchor value.
The first rendered matching element receives the spotlight.
Missing targets center the card, so write copy that also works without a spotlight.
Routed details use `RoutedAppBarConfig::with_guide` for the settings header.
The project drawer shows the active section's guide beside that section's label.
For tabs with separate tours, pass `guide` a memo of the selected tab's tour.

Read seen tours once when each control mounts and localize steps when the tour starts.
Mount the tour dialog only while it runs.
Keep listeners, effects, and timers inside the running overlay.
Anchor scrolling tab-rail containers to avoid scrolling the rail when revealing a target.
