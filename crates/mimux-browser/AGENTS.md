# Browser client

Read the [Leptos skill](../../.agents/skills/leptos-client/SKILL.md) for reactivity and browser lifetimes and [Client work](../../docs/agents/client.md) for navigation and shared UI contracts.

## Source ownership

The dependency direction is `app -> views -> shared`.

- `app` owns providers, routing, persistent navigation, global styles, and application-lifetime browser resources.
- `views/<feature>` owns route views, components, state, API operations, browser adapters, and that feature's settings.
- `shared` owns domain-free UI and browser infrastructure.
- `views/settings` owns global settings and settings navigation.

A feature can share code even if it has no route.
Manage browser APIs and resource lifetimes in components. Keep decisions in pure functions you can test on the host.
Import shared feature code from the module that defines it. Keep that module independent of the screens that call it and their private state.
Pass navigation and actions through callbacks so shared code doesn't need to import its caller or `app`.
Do not add separate `entities`, `features`, or `widgets` layers.

## Stylesheets

[The SCSS entrypoint](src/app/styles/app.scss) and its assembly modules own stylesheet ordering; the base reset, theme tokens, and shared motion stay central.
Place component styles beside their Rust owner with the same filename stem; closely related components may share their owner's stylesheet.
Keep the static document styles beside [the HTML shell](index.scss).
Colocated styles expose explicit Sass mixins, which the assembly modules include in cascade order within the owning layer.
Use semantic component and element classes in Rust markup, with data or ARIA attributes for states.
Keep related declarations together and nest state selectors and media queries in their owning component rule.
Anchor `:has()` to the component it styles. The browser rechecks the selector when a descendant changes.
Putting it on `html`, `body` or `#app` can force a page-wide style recalculation on each terminal write.
Use [shared mixins](src/shared/styles/_mixins.scss) for repeated styling behavior; do not add utility class catalogs or utility-string interpreters.
These are ordinary SCSS modules; reserve `.module.scss` for a build that implements CSS Modules.
The `components` layer owns shared controls; `compositions` owns their feature-specific layout and presentation overrides.
[The native stylesheet compiler](../../xtask/src/verbs/styles.rs) builds the generated CSS [the application](Trunk.toml) consumes.
Generated output stays outside source watchers, and identical output preserves its timestamp.
Trunk's selected profile controls expanded development output or compressed release output with browser compatibility fallbacks.
Webfonts are client assets with [their provenance](src/app/assets/fonts/PROVENANCE) and licenses, which the service worker precaches, so the application shell needs no third-party origin.

## Modules

Use sibling module roots: `foo.rs` declares children from `foo/` with the narrowest useful visibility.
Do not add `mod.rs`.
Prefer qualified defining-module paths; reserve re-export facades for deliberate cohesive APIs.
Name routable components `XView` and place them in `x_view.rs` under the owning feature.
Use the full path for a trait that appears only in a component's return type. [Cargo](../../.cargo/config.toml) sets Leptos's `erase_components` for Wasm builds, so an import used in host tests would be unused in Wasm.
