---
name: leptos
description: "Use when writing or editing Leptos 0.8 CSR code in crates/frontend/client: components, view!, signals/RwSignal/Memo/Effect, provide_context/use_context, leptos-use, wasm/Trunk mounting, class/style markup, Tailwind v4 styling, or client build issues."
---

# Leptos 0.8 CSR

This repo's frontend is `sapp-client`: Leptos 0.8 CSR, Rust to `wasm32-unknown-unknown`, built by Trunk. Do not port old Leptos patterns from memory: no `cx`, `Scope`, `create_signal`, or `create_effect`.

## Hard Rules

- **Style client-owned UI with Tailwind v4 utilities inline in `view!`.** No `.module.css`, no `import_crate_style!`, no class constants. Stylance is retired.
- **Theming lives in CSS**, not Rust: `crates/frontend/client/styles/tailwind.css` bridges semantic tokens via `@theme inline` (`--color-bg: var(--bg)`, etc.) and defines each theme as a `[data-theme="…"]` block built on Tailwind's built-in color ramps (e.g. `--accent: var(--color-emerald-400)`). Switch themes by setting the `data-theme` attribute on `:root` (`theme/mod.rs`); the only value Rust sets at runtime is the custom `--accent`.
- **Global layer** (`styles/tailwind.css`): `@import "tailwindcss"`, `@source "../src"` (so Tailwind's literal-class scanner walks the Rust source), the `@theme inline` bridge, the `[data-theme]` ramp blocks, the `#app`/`.screen` layout + safe-area + **SSH-0052 keyboard** rules, and keyframes. Component visuals are utilities on the component itself, not new global selectors.
- **Literal-scan rule:** Tailwind's build only sees literal class strings inside `.rs` files — it does not evaluate Rust at build time. Conditional classes must emit a full literal string per branch (`if active { "bg-accent text-bg" } else { "bg-surface text-dim" }`), or use Leptos `class:name=move || bool` bindings for single-class toggles. Never concatenate runtime class-name fragments (`format!("bg-{color}")` etc.) — Tailwind cannot see the result and will not generate the utility.
- **Reuse boundary — component vs. inline:** a reusable stateless presentation shape (any element count) → extract a Leptos component in `shared/ui`, co-locating structure + classes + behavior. Inline the Tailwind utilities (even when repeated) only when a component can't own the shape: per-site structural variation (polymorphic root tag, arbitrary reactive `class:` bindings), a single utility, or a single-use site. Do **not** hide a repeated run behind an `@utility { @apply … }` component bundle or a class constant. `tailwind.css` holds only global/theme/keyframe CSS — no component bundles.
- **xterm chrome** is documented external DOM: it reads resolved CSS vars normalized to `rgb()` via `TermTheme::from_root_vars`, because xterm.js cannot parse `oklch()` (Tailwind v4's native color format). Keep that normalization at the boundary; do not feed xterm raw `oklch()` values.
- Use `models` directly for validated entities and value objects, and use `wire` directly for HTTP and WebSocket DTOs. `transport` remains the client-only connection state machine.
- Put pure logic in host-testable modules. Browser APIs and direct DOM calls stay in thin component shells.

## Reactivity

- Import the prelude: `use leptos::prelude::*;`; add `use leptos::task::spawn_local;` for wasm async work not tied to a resource.
- Use `RwSignal::new` or `signal()`, `.get()`, `.set()`, `.update()`, and `Effect::new`.
- Reading a signal once in a component body is not reactive. Read inside `view!` closures: `{move || s.get()}` or `class=move || ...`.
- `.get()` clones and subscribes. Use `.with(...)` for borrowed reads, `.update(...)` for mutation, and `.get_untracked()` inside event handlers when no subscription is wanted.
- `Effect` subscribes to every signal it reads; use `.get_untracked()` for values that should not retrigger it.
- For a fetch (`gloo_net`, etc.) whose future is `!Send` — the norm for browser/wasm I/O — use `LocalResource::new(|| async move { ... })`, not `Resource::new` (requires `Send` futures, won't compile against a `gloo_net` fetch). `.get()` returns `Option<T>` (`None` while pending) — a drop-in for a hand-rolled `RwSignal<Option<T>> + spawn_local`, and preferable: the resource is torn down with its owning scope, where a bare `spawn_local` future outlives an unmounted view and can write into a dead signal.

## View Patterns

- Components are `#[component] fn Name(...) -> impl IntoView`; props are function parameters.
- Use `prop:value=move || value.get()` for controlled inputs, not `value=`.
- Different `match`/`if` view arms need `.into_any()`; empty arms use `().into_any()`.
- Use keyed `<For>` with stable keys. Put mutable row fields in their own signals when same-key rows update in place.
- Context is keyed by type: wrap shared signals/callbacks in newtypes, provide near the owner, and use `.expect("... ctx")` for programmer-error missing context.
- Closure-typed props (e.g. an `on_click` a parent passes to a child) are `Callback<T>` (`Callback<()>` for no payload), from the prelude — not a raw `impl Fn`. Construct with `Callback::new(move |arg| ...)`, invoke with `.run(arg)`.
- Browser lifecycle handlers outlive the moment they were installed. For WebSocket reconnect, `visibilitychange`, timers, or DOM events that replace a resource, make stale events prove they still target the current resource before they mutate state or reconnect. A late `close` from an obsolete socket must be a no-op; close the old resource best-effort after installing the replacement, but assume its events may still fire.

## Build And Test

- Client host tests: `cargo test --quiet --manifest-path crates/frontend/client/Cargo.toml`.
- Client build: `just build-client` so style generation and Trunk stay in the repo path. Trunk's `pre_build` hook runs `cargo run -p xtask -- tailwind`, which compiles `styles/tailwind.css` into the gitignored `styles/generated.css` bundle Trunk links.
- Formatting gate: `just fmt-check` (rustfmt + leptosfmt + markdown formatting).
- Served UI/browser-lifecycle changes need an embedded artifact check: run `just build-client && just build`, then the focused spec from `tests/e2e` or `just test --e2e` for the full browser gate. `just test` (default, no flags) does not run browser specs.
- If adding browser APIs, enable the matching `web-sys` feature in `crates/frontend/client/Cargo.toml`.
- Need wall-clock time in a component? `OffsetDateTime::now_utc()` needs `time`'s `wasm-bindgen` feature on `wasm32-unknown-unknown`; bridge through the already-present `js_sys::Date` instead: `OffsetDateTime::UNIX_EPOCH + time::Duration::milliseconds(js_sys::Date::now() as i64)`. Keep the call in the component shell, not the pure logic it feeds.
