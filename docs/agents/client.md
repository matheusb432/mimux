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

## Modules

Modules with children use sibling module roots: `foo.rs` declares modules from `foo/` with the narrowest useful visibility.
In this application, prefer qualified paths to defining modules because forwarding hides ownership and burdens maintenance.
Reserve re-export facades for deliberate cohesive APIs, especially downstream-facing library APIs.
Do not add `mod.rs` or depend upward.
Routable components use the name `XView` and live in `x_view.rs` under the owning feature.

## Browser boundary

Keep browser APIs and resource lifecycles in component shells. Keep decisions pure and host-testable. Deserialize wire responses at the boundary and convert them to available validated model types before product logic uses them.

Follow [Verification](verification.md) for host, browser, and served-artifact checks.

## Dialogs

Use the shared dialog header X through `close_label`. Confirmation content lives in `shared/ui/dialog/confirmation_dialog.rs`; `on_close` handles cleanup when the X is pressed, and `close_disabled` disables that control during pending work.

Place confirm, copy, and destructive actions in `DialogActions` as labeled `IconButton` controls. Use `aria_busy` during submission and `IconButtonTone::Danger` for destructive actions. Keep dismissal in the header instead of adding a Cancel or Close footer button.
