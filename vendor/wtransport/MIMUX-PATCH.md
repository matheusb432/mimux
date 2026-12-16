# Mimux patch to wtransport 0.7.2

This directory is the published `wtransport` 0.7.2 crate (upstream commit recorded in `.cargo_vcs_info.json`) with one change, applied through `[patch.crates-io]` in the workspace manifest.
[`LICENSE-MIT`](LICENSE-MIT) and [`LICENSE-APACHE`](LICENSE-APACHE) come from the root of [wtransport](https://github.com/BiagioFesta/wtransport) at that commit.
Remove the directory and the patch entry once an upstream release includes an equivalent fix.
`rustfmt.toml` turns formatting off here, so `cargo fmt --all` leaves upstream's sources as they are.

## Problem

The connection driver polls `RemoteSettingsStream::run` and `ConnectStream::run` inside a `tokio::select!` loop that recreates them on every iteration.
Both read HTTP/3 frames with `Frame::read_async`, which consumes the frame type, length, and payload across separate awaits.
When another branch wins the select while a frame has only partly arrived, the consumed bytes are lost and the stream desynchronizes.
On the control stream this closes the connection with `H3_FRAME_UNEXPECTED` (261) or `H3_EXCESSIVE_LOAD` (263), or loses SETTINGS so the session never completes.
Concurrent handshakes exercise this cancellation path.

## Change

`src/driver/streams/mod.rs` adds `DetachedRun`, which runs a reader in its own task and exposes a cancel-safe `wait`.
`RemoteSettingsStream` (`settings.rs`) and `ConnectStream` (`connect.rs`) read their frames through it, so the driver loop can cancel `run` without losing bytes.
The task is aborted when its owner drops.
