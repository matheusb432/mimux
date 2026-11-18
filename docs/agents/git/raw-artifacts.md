# Raw diff artifacts

Read this when changing `--raw` output, document rendering, inline assets, or offline browser behavior.

`gtl-infra`'s artifacts module renders application diff views into one self-contained HTML document.
It consumes domain data and `gtl-parser` semantic rows directly and owns its markup, copy, and CSS.
It has no dependency on native presentation, viewer row contracts, or a frontend build.

## Document behavior

Artifacts always render unified diffs.
Generation honors configured density, line wrapping, theme, language, and repository extension filters.
Include unified layout and the renderer version in the artifact range-cache key.

Artifacts for diff text go under `<data root>/artifacts/diff-text` by content hash without a sidecar; the store keeps the newest 64.
Their header names the text label instead of a branch comparison.
Review exports render the viewer's shown content with comments beneath their lines and outdated comments, with their excerpts, beneath each file header.
They go under `<data root>/artifacts/reviews` the same way and never answer range-cache lookups.

Every repository is a document section, reachable through ordinary fragment links.
Each repository includes commit details, a linked file index, and file sections using native `details` and `summary` elements.
The file index and commit list start collapsed, with their contents hidden until expanded.
Individual file diffs start expanded.
Lines longer than 500 Unicode scalar values start with a collapsed preview; expanding them reveals the complete embedded source.
Parser work limits may skip syntax highlighting for large lines or hunks, but must not truncate document content.
Hidden files are disclosed with the saved filter rule and their paths.

The document follows the viewer's monospace typography, compact file headers, line gutters, syntax colors, and theme palettes.
Wide layouts place the file index and commits beside the diff; narrow layouts place them above it.
Phone layouts use compact code text and prevent automatic text inflation in wide diff tables while preserving browser zoom.
Only the configured palette is embedded, together with the document styles, and both are covered by the CSP stylesheet hash.

A `file://` artifact requires no JavaScript, server, WASM, resource requests, or storage.
Navigation, folding, line expansion, selection, and copying use native browser behavior.
The document has no custom search, dialogs, copy buttons, or application toolbar.

## Safety and verification

All repository text and attributes pass through the artifact renderer's HTML escaping boundary.
IDs are generated from repository and file positions, never from paths.
The CSP denies scripts, network access, external resources, and style attributes; it permits only the exact hash of the embedded stylesheet.

Edit `crates/gtl-infra/src/artifacts/document.css` and `themes/*.css` beside it directly; Cargo embeds them as native CSS.
Keep the artifact-owned palette values visually aligned with the viewer tokens without importing viewer assets or adding a build dependency.
Keep presentation strings in the artifact-owned `labels.rs` for English and Brazilian Portuguese.
Run artifact tests.
Unit tests cover escaping, complete content, language, generation settings, filter disclosures, anchors, and deterministic size budgets.
Use matching fixtures and environments for size comparisons.
