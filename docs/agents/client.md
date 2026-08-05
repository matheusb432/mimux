# Client work

Read `.agents/skills/leptos-client/SKILL.md` before writing, reviewing, debugging, or testing the Leptos client. The skill owns framework mechanics; this document owns repository slice boundaries.

## Slice ownership

The dependency direction is `app -> views -> entities -> shared`.

- `app` composes providers, routes, persistent navigation, global styles, and application-lifetime browser resources.
- `views` owns route views, view state, and view-specific browser adapters.
- `entities` owns reusable state and operations with product meaning.
- `shared` owns domain-free presentation and browser infrastructure.

Do not add a `features` or `widgets` layer until concrete ownership or reuse requires it. Views receive navigation callbacks instead of importing `app` or sibling views. The app router owns route paths.

## Modules

Modules with children use sibling facades: `foo.rs` declares and exposes selected items from `foo/`. Do not add `mod.rs`, import another slice's children, import between sibling slices, or depend upward. Routable components use the name `XView` and live in `x_view.rs` at the view-slice root. Facades contain only module declarations and selected imports or re-exports.

## Browser boundary

Keep browser APIs and resource lifecycles in component shells. Keep decisions pure and host-testable. Deserialize wire responses at the boundary and convert them to available validated model types before product logic uses them.

Follow [Verification](verification.md) for host, browser, and served-artifact checks.
