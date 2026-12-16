# Vendored forks

[`vendor/`](../../vendor) holds copies of upstream crates that Mimux builds with local changes.
Each copy's `MIMUX-PATCH.md` owns its exact base, what it changes and why, and how to upgrade or drop it; this page indexes them.

| Fork | Base | Reached through | Why Mimux carries it |
| --- | --- | --- | --- |
| [error-meta](../../vendor/error-meta/MIMUX-PATCH.md) | error-meta, an unpublished derive library | the workspace's `error-meta` path dependency | Keeps builds independent of a separate checkout of the library. |
| [libghostty-vt](../../vendor/libghostty-vt/MIMUX-PATCH.md) | `crates/libghostty-vt` of [libghostty-rs](https://github.com/uzaaft/libghostty-rs) | a path dependency of mimux-terminal-engine | Adapts the safe wrapper to the pinned Ghostty C API and binds APIs the terminal engine needs beyond upstream's wrapper. |
| [libghostty-vt-sys](../../vendor/libghostty-vt-sys/MIMUX-PATCH.md) | `crates/libghostty-vt-sys` of libghostty-rs | a path dependency of libghostty-vt | Builds a pinned, patched Ghostty offline instead of cloning it during the build. |
| [wtransport](../../vendor/wtransport/MIMUX-PATCH.md) | the published wtransport crate | `[patch.crates-io]` in the workspace manifest | Lets the connection driver cancel its stream reads without losing bytes. |
| [wtransport-proto](../../vendor/wtransport-proto/MIMUX-PATCH.md) | the published wtransport-proto crate | `[patch.crates-io]` in the workspace manifest | Skips unknown HTTP/3 frames whole, so a peer that sends one, as Chromium does, keeps its connection. |

## Adding or refreshing a fork

Check the license declaration and carry the corresponding texts and notices from the pinned revision, including those at the upstream repository root.
Give each copy a `MIMUX-PATCH.md` that names its upstream source and exact base, lists every change with its reason, and says how to upgrade or remove the copy, and give it a row here.
List the directory in the [workspace manifest](../../Cargo.toml)'s `exclude`, which keeps it out of the workspace's members.
