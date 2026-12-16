# Mimux patch to libghostty-vt

This directory is `crates/libghostty-vt` from upstream [libghostty-rs](https://github.com/uzaaft/libghostty-rs) master at commit `0ef80413de1326685743378efbfa06d849e041a7`, which declares 0.2.1.
`mimux-terminal-engine` depends on it by path rather than through `[patch.crates-io]`, because `cargo install` of a member outside the engine's graph warns about every unused patch.
The upstream workspace offers [MIT](LICENSE) or [Apache-2.0](LICENSE-APACHE). The MIT text comes from the repository root and the Apache text from the [Apache Software Foundation](https://www.apache.org/licenses/LICENSE-2.0.txt).
`rustfmt.toml` turns formatting off here, so `cargo fmt --all` leaves upstream's sources as they are.

## Compatibility

The wrapper adapts to the [pinned Ghostty C API](../libghostty-vt-sys/ghostty-pin.env).
Check those adaptations when changing either vendored crate.

## Change

- `Cargo.toml` writes out the workspace-inherited fields and resolves `libghostty-vt-sys` from the sibling [vendored crate](../libghostty-vt-sys/MIMUX-PATCH.md), which builds the pinned Ghostty offline.
- `Terminal::vt_write_until_ground` in `src/terminal.rs` calls `ghostty_terminal_vt_write_until` with the ground boundary, because the pinned Ghostty removed `ghostty_terminal_vt_write_until_ground`.
- `Terminal::mouse_shift_capture` in `src/terminal.rs` reads the XTSHIFTESCAPE request through the C API data that the sibling crate's Ghostty patch adds.
- `Terminal::set_visible` in `src/terminal.rs` sets the view's visibility through the C API option that the sibling crate's Ghostty patch adds.
- `ImageIterator`, `ImageIteration`, `ImageProtocol`, `ImageLayer`, and `Snapshot::image_placements_generation` in `src/render.rs` bind the render state's image list, which positions every kitty placement, including Unicode placeholder and relative ones.
- `RenderState::snapshot` in `src/render.rs` reads the state the last update captured without updating it again, so the engine can publish the frame it captured when a render hold began after the terminal has moved on.
- `Terminal::kitty_animation_tick` in `src/kitty/graphics.rs` binds `ghostty_kitty_graphics_animation_tick`, which advances playing kitty animations.
- `set_png_decoder` in `src/kitty/graphics.rs` registers its C callback once per process instead of on every call, because libghostty keeps the callback in an unsynchronized global that a terminal on another thread may be reading; each thread's decoder stays thread-local.

Upstream's `tests/` are omitted.

## Upgrading

Before adopting a published wrapper, verify compatibility with the pinned Ghostty C API and preserve the behaviors listed under [Change](#change), either supplied by the release or reapplied locally.
Keep this vendored wrapper while local adaptations are needed; update `src/` from a compatible upstream revision and upgrade `libghostty-vt-sys` with it.
When the release supplies the required API and behavior, replace this directory with that dependency and keep a `[patch.crates-io]` entry pointing `libghostty-vt-sys` at `vendor/libghostty-vt-sys` for the offline build.
