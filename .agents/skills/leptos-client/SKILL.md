---
name: leptos-client
description: Use when writing or maintaining Mimux's Leptos CSR client in crates/mimux-browser, including reactivity, browser lifecycles, SCSS, or model and wire boundaries.
---

# Mimux Leptos Client

[Browser instructions](../../../crates/mimux-browser/AGENTS.md) own layout and styles; [Client work](../../../docs/agents/client.md) owns product UI contracts.

## Reactivity and lifetime

Use `RwSignal`, `Memo`, `Effect::new`, `Callback`, and `LocalResource` with tracked reads inside reactive closures.
Effects synchronize external state; keep derived values in memos.
Use `LocalResource` for view-owned fetches and feature query helpers for shared cached reads.
Use `spawn_local` for event work with owner or generation checks against stale results.
Capture required contexts before awaits or navigation; clean up browser listeners and timers with their owner.
Provide typed context newtypes near their lifetime owner.

## Components and boundaries

Keep validated IDs through signals, callbacks, maps, keyed rows, and navigation.
Convert gRPC responses into available model types before product decisions.
Use `Callback<T>`, stable `<For>` keys, `prop:value` for controlled inputs, and `.into_any()` for mixed view branches.
Use private forwarding components when attribute tuple limits require them.
Follow [stylesheet ownership](../../../crates/mimux-browser/AGENTS.md#stylesheets) when adding classes or changing [theme values](../../../crates/mimux-browser/src/app/styles/tokens.scss).

Follow [Verification](../../../docs/agents/verification.md#client-and-browser-changes) for test selection.
