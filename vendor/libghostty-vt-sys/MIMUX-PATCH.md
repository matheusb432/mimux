# Mimux patch to libghostty-vt-sys

This directory is `crates/libghostty-vt-sys` from upstream [libghostty-rs](https://github.com/uzaaft/libghostty-rs) master at commit `0ef80413de1326685743378efbfa06d849e041a7`, whose manifest declares 0.2.1.
The sibling [`libghostty-vt`](../libghostty-vt/MIMUX-PATCH.md) safe wrapper depends on it by path.
`src/lib.rs` and `README.md` are upstream's; `src/bindings.rs` is regenerated for the pinned Ghostty commit.
The crate shares the [wrapper's licensing](../libghostty-vt/MIMUX-PATCH.md) and carries both [MIT](LICENSE) and [Apache-2.0](LICENSE-APACHE) texts.
[`LICENSE-GHOSTTY`](LICENSE-GHOSTTY) covers Ghostty's headers, from which `src/bindings.rs` is generated.
`rustfmt.toml` turns formatting off here, so `cargo fmt --all` leaves upstream's sources as they are.

## Problem

The upstream script clones Ghostty from GitHub unless `GHOSTTY_SOURCE_DIR` is set. Zig can also fetch packages during the build unless `GHOSTTY_ZIG_SYSTEM_DIR` is set.
Relying on Cargo's `[env]` for an offline build is fragile because Cargo reads it from the invoking directory's configuration.

The script also passes Zig 0.15's `--global-cache-dir` flag, which Zig 0.17 removed. It ignores Cargo's job limit and reports missing source files with a bare assertion.

## Change

- `ghostty-pin.env` pins the commit that the Ghostty release tag named in its comment points to, the SHA-256 of its GitHub source archive, and the SHA-256 of `patches/*.patch` concatenated in name order.
  The root `fetch-ghostty-vt` recipe reads it, verifies the archive, applies the patches, checks that the Zig it runs matches the source's `minimum_zig_version`, and runs `zig build --fetch=all` so Zig fetches every package, transitive ones included, and checks each against the hash the verified source declares.
  The result lands in `${XDG_CACHE_HOME:-~/.cache}/mimux/ghostty-vt/<commit>` as `source-<first 16 digits of the patch digest>/` and the extracted packages in `zig-pkg/`.
  Every checkout and worktree shares it, and checkouts on different patch sets keep separate sources.
- `patches/mouse-shift-capture.patch` adds `GHOSTTY_TERMINAL_DATA_MOUSE_SHIFT_CAPTURE` to the C API, which reports the XTSHIFTESCAPE request that Ghostty's own surface reads for `mouse-shift-capture`; `src/bindings.rs` carries its constant.
- `patches/visibility.patch` adds `GHOSTTY_TERMINAL_OPT_VISIBLE` to the C API, which sets the visibility that mode 2033 and `CSI ? 998 n` report and sends a mode 2033 report when it changes, as Ghostty's own surface does from its occlusion state; `src/bindings.rs` carries its constant.
- `build.rs` builds the static archive from that cache with `zig build --system <zig-pkg>`, so Zig cannot fetch, passes Cargo's `NUM_JOBS` as Zig's `-j`, uses `ReleaseFast` for every profile unless `LIBGHOSTTY_VT_SYS_OPTIMIZE` overrides it, and names the recipe when the cache is missing.
  Zig's build cache is `zig-cache/` beside the source, so checkouts on one pin share it and only the first of them compiles; `cargo clean` leaves it, and removing it makes the next build compile again.
- `build.rs` then copies the archive with `llvm-objcopy` (falling back to GNU `objcopy` when LLVM is absent), making local each weak definition whose name lacks a leading `_`: the C library functions, such as `memcmp`, `memcpy`, `strlen`, and the math functions, that the archive's bundled Zig compiler runtime defines.
  Left global, they replace glibc's versions in every binary that links the archive, Rust code included; the engine's `c_library` integration test checks that they resolve to glibc.
- The build script, the recipe, and `.cargo/zig-cc` run `ZIG` if set, else `zig` on `PATH`.
  The script and the recipe reject any Zig that is not a release with the source's `minimum_zig_version` major.minor, such as a development build.
- The manifest drops the bindgen tool, pkg-config probing, and dynamic linking.

## Regenerating the bindings

Upstream's `tools/gen_bindings.rs` generates `src/bindings.rs`.
Run it from an upstream checkout at the vendored commit, against the headers the Mimux build installed, with C23 so clang honors Ghostty's `int`-typed enums as upstream's toolchain does:

```sh
BINDGEN_EXTRA_CLANG_ARGS=-std=c23 DOCS_RS=1 \
  GHOSTTY_INCLUDE_DIR=<OUT_DIR of this crate>/ghostty-install/include \
  cargo run -p libghostty-vt-sys --features bindgen-tool --bin gen-bindings
```

`DOCS_RS` keeps upstream's build script from cloning Ghostty.
Copy the generated file here.

## Upgrading

Upgrade this crate and `libghostty-vt` together. See the [wrapper's patch notes](../libghostty-vt/MIMUX-PATCH.md#upgrading).

1. Rebase the patches onto the new release tag's commit. Drop any changes upstream has adopted.
2. Record the tag, commit, archive checksum and patch digest in `ghostty-pin.env`. The fetch recipe prints the digest it expects.
3. Set Zig in the root `mise.toml` to the source's `minimum_zig_version`. Run `mise lock` to refresh `mise.lock`.
4. Run `just fetch-ghostty-vt` and [regenerate the bindings](#regenerating-the-bindings).
5. Compare `include/ghostty/vt/` between the old and new commits. The C API is unstable. A change to an option's type can compile cleanly and still fail at runtime.
6. Remove the old commit's cache directory once no checkout pins it.
