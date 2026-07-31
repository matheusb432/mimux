---
name: leptos-client
description: Use when writing, reviewing, debugging, or testing Mimux's Leptos 0.8 CSR client in crates/frontend/client, including components, reactivity, browser lifecycle, Tailwind v4, Trunk, or client model and wire boundaries.
---

# Mimux Leptos Client

Build a thin browser shell around validated domain types and host-testable decisions. `AGENTS.md` owns slice rules and repository commands; this skill owns Leptos mechanics and client boundary judgment.

## Decision table

| Situation | Decision |
| -- | -- |
| HTTP or WebSocket response | Deserialize `wire`, then immediately convert to an available `models` type |
| Reactive identity | Keep the validated newtype through signals, callbacks, maps, keyed rows, and navigation |
| Page-owned browser fetch | Use `LocalResource` |
| Event-triggered async work | Use `spawn_local` with explicit lifetime and stale-result protection |
| Reused product-aware UI | Place it with its `entities` owner |
| Reused domain-free presentation | Place it in `shared/ui` |
| Page-only state or projection | Keep it in that page |

Do not add a client wrapper, service, helper, or module only to rename an existing type, serve one caller, or enable a test. Put invariant-aware queries on the owning `models` aggregate; keep UI projections in the page.

## Leptos 0.8

Use `RwSignal`, `Memo`, `Effect::new`, `Callback`, and `LocalResource`; never use `cx`, `Scope`, `create_signal`, or `create_effect`. `.get()` clones and subscribes, `.with()` borrows and subscribes, `.update()` mutates, and `.get_untracked()` reads without adding a dependency. Read reactive values inside closures. Every `Effect` must have intentional dependencies and an external synchronization purpose.

```rust
let results = LocalResource::new(move || {
    let query = query.get();
    async move { api::search(&query).await }
});
```

`LocalResource` accepts browser-local `!Send` futures, reruns when tracked sources change, publishes only the latest invocation, and is disposed with its owner. Use `spawn_local` for work initiated by an event, not as a resource substitute.

Use typed context newtypes provided near their lifetime owner. Use `Callback<T>` for component actions, stable typed keys for `<For>`, `prop:value` for controlled inputs, and `.into_any()` for heterogeneous view branches.

## Browser and views

Manually retained WebSocket, timer, and listener callbacks, plus `spawn_local` completions, must prove they still target the current resource before mutating state. Use a generation or identity token, invalidate it before replacement or cleanup, and unregister browser resources on disposal. Do not duplicate `LocalResource` invocation tracking.

Use literal Tailwind v4 classes in `view!`; runtime-built class names are not scanned. Put global themes, safe-area rules, keyframes, and xterm CSS-variable bridging in `src/app/styles/tailwind.css`. Normalize resolved xterm colors to `rgb()` at the browser boundary.

## Tests

Test repository-owned decisions at their cheapest boundary. Do not test Leptos primitives, derived serialization, or invariants already enforced and tested by `models`. Keep browser APIs in component shells, pure decisions host-testable, and use browser tests only for distinct DOM, routing, lifecycle, or served-artifact behavior. Follow `AGENTS.md` for commands.
