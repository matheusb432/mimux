# Diff row streaming

Read this when changing viewer identity, row sessions, demand paging, caches, or transport framing.
The contracts live in `crates/gtl-wire/src/viewer.rs` and `crates/gtl-wire/proto/gtl/v1/viewer.proto`; keep numeric limits there and in their tests.

`ViewerViewIdentity` authorizes a request for one tab, generation, and render choice.
`ViewerRowContentId` identifies row content independently of tab presentation, so identical content can share cached rows.
Change the content hash domain when the same source and layout would project different rows.

Each row request specifies the full identity, the file, and a bounded row range.
For each file, the server sends `FileStarted`, ordered row batches, then one `FileFinished` or `FileFailed`.
Each event carries the identity and sequence number. Clients reject stale or out-of-order events.

`gtl-application` owns immutable view snapshots and parser windows.
`gtl-server` validates identity and streams bounded events.
`gtl-client` owns native sessions and response decoding.
mimux-gui's [diff document](../../../crates/mimux-gui/src/git_viewer/document.rs) requests the visible and nearby windows one at a time and owns a bounded row cache.
Invalidate cached rows when the server changes; reconnecting to the same server can reuse completed windows.

Check application projection, wire codecs, server row sessions, client decoding, and native viewport tests when those boundaries change.
Inspect loading, scrolling, selection, and copying in the git window with `just gui git-window`.
