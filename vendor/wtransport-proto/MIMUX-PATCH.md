# Mimux patch to wtransport-proto 0.7.2

This directory is the published `wtransport-proto` 0.7.2 crate (upstream commit recorded in `.cargo_vcs_info.json`) with one change, applied through `[patch.crates-io]` in the workspace manifest.
[`LICENSE-MIT`](LICENSE-MIT) and [`LICENSE-APACHE`](LICENSE-APACHE) come from the root of [wtransport](https://github.com/BiagioFesta/wtransport) at that commit.
Remove the directory and the patch entry once an upstream release includes an equivalent fix.
`rustfmt.toml` turns formatting off here, so `cargo fmt --all` leaves upstream's sources as they are.

## Problem

HTTP/3 peers may send frames of types the receiver does not know, and the receiver skips them (RFC 9114 §9).
`Frame::read` and `Frame::read_async` return `ParseError::UnknownFrame` after reading only such a frame's type, and the stream readers in `stream.rs` read on, so the frame's length is parsed as the next frame's type ([upstream issue #327](https://github.com/BiagioFesta/wtransport/issues/327)).
A PRIORITY_UPDATE frame on a client's control stream, which Chromium sends on its HTTP/3 connections, makes the server close the connection with `H3_EXCESSIVE_LOAD` (263); other unknown frames give `H3_FRAME_UNEXPECTED` (261) or a stream that waits for bytes that never come.

## Change

This copy includes the parser fix from upstream commit `6e82078` in [PR #334](https://github.com/BiagioFesta/wtransport/pull/334). It omits the PR's other driver changes.
`frame.rs` reads an unknown frame's length and payload before returning `UnknownFrame`. The same payload limit applies to known and unknown frames.
In `stream.rs`, a skipped frame still counts as the first frame on a bidirectional stream.

The upstream unit tests in `frame.rs` and `stream.rs` cover the parser. The server's [WebTransport endpoint tests](../../crates/mimux-server/src/webtransport/tests.rs) cover a client that sends PRIORITY_UPDATE.
