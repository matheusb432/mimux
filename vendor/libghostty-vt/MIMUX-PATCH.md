# Mimux patch to libghostty-vt

This directory is `crates/libghostty-vt` from upstream
[libghostty-rs](https://github.com/uzaaft/libghostty-rs) master at commit
`0ef80413de1326685743378efbfa06d849e041a7`, which still declares 0.2.1. `mimux-terminal-engine`
depends on it by path rather than through `[patch.crates-io]`, because `cargo install` of a member
outside the engine's graph warns about every unused patch. `LICENSE` is the crate's MIT license.

## Problem

The latest published release, 0.2.2, binds a Ghostty older than the
[pinned](../libghostty-vt-sys/ghostty-pin.env) release, built with an older Zig, whose C API has
since changed.

## Change

- `Cargo.toml` writes out the workspace-inherited fields and resolves `libghostty-vt-sys` from the
  sibling [vendored crate](../libghostty-vt-sys/MIMUX-PATCH.md), which builds the pinned Ghostty
  offline.
- `Terminal::vt_write_until_ground` in `src/terminal.rs` calls `ghostty_terminal_vt_write_until`
  with the ground boundary, because the pinned Ghostty removed `ghostty_terminal_vt_write_until_ground`.
- `Terminal::mouse_shift_capture` in `src/terminal.rs` reads the XTSHIFTESCAPE request through
  the C API data that the sibling crate's Ghostty patch adds.
- `ImageIterator`, `ImageIteration`, `ImageProtocol`, `ImageLayer`, and
  `Snapshot::image_placements_generation` in `src/render.rs` bind the render state's image list,
  which positions every kitty placement, including Unicode placeholder and relative ones.
- `Terminal::kitty_animation_tick` in `src/kitty/graphics.rs` binds
  `ghostty_kitty_graphics_animation_tick`, which advances playing kitty animations.
- `set_png_decoder` in `src/kitty/graphics.rs` registers its C callback once per process instead
  of on every call, because libghostty keeps the callback in an unsynchronized global that a
  terminal on another thread may be reading; each thread's decoder stays thread-local.
- `src/` is otherwise upstream's, and upstream's `tests/` are omitted.

## Upgrading

Once a published release binds a Ghostty commit at least as new as the pin, delete this directory,
depend on that release, and add a `[patch.crates-io]` entry that points `libghostty-vt-sys` at
`vendor/libghostty-vt-sys`, so the offline build stays. Until then, copy `src/` and
`README.md` from a newer upstream master, reapply the change above if still needed, and upgrade
`libghostty-vt-sys` with it.
