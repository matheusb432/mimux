# Files feature

Read this overview when changing directory browsing, file search, previews, or uploads.
Follow the source links for the behavior being changed, then use [Backend work](backend.md) or [Client work](client.md) for implementation guidance.

## Feature flow

Files opens either the home directory or the active profile's ordered project roots.
Directory navigation carries its path and optional project context in the URL; preview selection and search state belong to the view.
The browser calls the gRPC file service, whose adapter decodes requests and invokes application operations through bounded file-operation admission.
Application operations own listing, search, read, and upload decisions; infrastructure opens filesystem paths, applies project visibility, and stores uploads.

Profiles select the initial browsing scope, while projects supply configured roots, ignore settings, and upload destinations.
The authenticated app shell preloads and retains the active profile, project catalog, and active profile's file scope.
These queries refresh every 30 minutes; profile and project mutations invalidate the affected queries immediately.
Files derives header actions from the resolved profile, so an unresolved root never offers home-directory uploads.
Ordinary reads and uploads carry absolute paths. Project uploads carry the project ID and the confirmed destination; the application resolves the current setting and rejects a changed destination.
For the dependency rules behind this flow, read [Project architecture](architecture.md).

## Choose the owner

| Change | Start here |
| -- | -- |
| Directory URLs, refresh, Back/Forward | [App route adapter](../../crates/mimux-browser/src/app/files_route_view.rs) and [Files route values](../../crates/mimux-browser/src/views/files/files_route.rs) |
| Profile scope, search state, pagination, or cache invalidation | [Files view state](../../crates/mimux-browser/src/views/files/files_view_state.rs), [directory pages](../../crates/mimux-browser/src/views/files/directory_pages.rs), and [view API queries](../../crates/mimux-browser/src/views/files/api.rs) |
| Rows, search results, breadcrumbs, or preview presentation | [File browser](../../crates/mimux-browser/src/views/files/ui/file_browser.rs) and [file viewer](../../crates/mimux-browser/src/views/files/ui/file_viewer.rs) |
| Rendered Markdown, its link and image policy, or in-document anchors | [Markdown rendering](../../crates/mimux-browser/src/views/files/markdown_html.rs) and [Markdown pane](../../crates/mimux-browser/src/views/files/ui/markdown_preview.rs) |
| Text preview wrapping, line numbers, virtualization, or syntax colors | [Source layout](../../crates/mimux-browser/src/views/files/source_layout.rs), [source preview](../../crates/mimux-browser/src/views/files/ui/source_preview.rs), and [token decoding](../../crates/mimux-browser/src/views/files/syntax_tokens.rs) |
| Listing order, continuation tokens, or entry classification | [Directory listing](../../crates/mimux-application/src/files/list_directory.rs) and [shared Files vocabulary](../../crates/mimux-application/src/files.rs) |
| Search roots, traversal, ranking, or partial results | [Search operation](../../crates/mimux-application/src/files/search_files.rs) and [search model](../../crates/mimux-models/src/files.rs) |
| Preview reads or upload constraints | [Read operation](../../crates/mimux-application/src/files/read_file.rs), [upload operation](../../crates/mimux-application/src/files/upload_file.rs), and [validated upload values](../../crates/mimux-models/src/files.rs) |
| Highlighted languages, file-name detection, or token classes | [Syntax highlighting crate](../../crates/mimux-ast-parser/src/language.rs) and its [capture mapping](../../crates/mimux-ast-parser/src/highlight.rs) |
| Project upload destinations and collision handling | [Upload directory value](../../crates/mimux-models/src/project/upload_directory.rs), [project upload operation](../../crates/mimux-application/src/files/upload_project_file.rs), and [upload storage](../../crates/mimux-infra/src/fs/project_upload.rs) |
| Upload selection, confirmation, and terminal entry point | [Shared upload flow](../../crates/mimux-browser/src/views/files/upload_file.rs) and [terminal quick upload](../../crates/mimux-browser/src/views/terminal/ui/terminal_quick_upload.rs) |
| gRPC contract, admission, or filesystem behavior | [File service adapter](../../crates/mimux-server/src/grpc/files.rs), [admission owner](../../crates/mimux-server/src/file_operations.rs), and [filesystem adapters](../../crates/mimux-infra/src/fs.rs) |

## Preserve the contracts

- Files hides dot-prefixed entries by default in listings and search, before pagination and recursive traversal.
  The options menu remembers the choice per browser across profiles and includes it in request and cache identity.
- Hidden-file visibility composes with project ignore rules.
  Explicit paths and open previews remain accessible; an explicitly opened hidden directory still filters its own dot-prefixed children.
- Listing and search share application entry classification, including symlinks and missing metadata.
- Directory pages use a total order: directories first, then lowercase name, then original name.
  A continuation token binds its cursor to the canonical directory and project settings; continuation does not require the previous entry to still exist.
- Search distinguishes folder and recursive traversal, does not descend into symlink directories, and reports incomplete results when bounds or unavailable locations prevent a complete walk.
  Read the search operation for current limits and ranking precedence.
- Reads bound both metadata size and bytes actually read.
  Reads of UTF-8 source in a supported language attach Tree-sitter token ranges when the text fits the highlighting cap; anything else previews as plain text.
  Uploads use validated directory, filename, and byte values, and the storage port requires atomic creation without replacing an existing file.
- Project uploads create the destination on first upload and number duplicate filenames. Opening an absent upload destination is read-only.
  Uploads under the project's `.mimux` directory ensure `.mimux/.gitignore` ends with `*`, preserving existing text.
  The Files upload menu offers uploads to the project destination or current directory, plus an action to open the project uploads folder. That browsing route bypasses Git filtering within the configured destination.
- Files reloads listings in place when the active profile changes and never navigates.
  Workspace Files views stay mounted while hidden, so a redirect would pull the user away from Home or settings.
- Keep directory query identity, accumulated pages, and invalidation consistent.
  All mounted Files views share a listing generation.
  Changes to project roots, Git-ignore mode, upload destinations, or availability advance it and discard retained pages and search results, including in hidden workspace contexts.
  Source, image, and Markdown reads are shared cached queries owned by [the Files feature](../../crates/mimux-browser/src/views/files/read_file.rs), also used by terminal quick-read.
- HTML and Markdown previews offer rendered and source modes; source mode is the text preview.
  The app opens an authenticated [HTTP preview](../../crates/mimux-server/src/http/file_preview.rs) and receives a scoped URL with the file's name and directory structure before mounting the rendered HTML frame.
  Relative links and assets resolve within the original file's canonical directory, including its subdirectories; canonical paths outside that directory, including symlink targets, are denied.
  Reads retain the original bytes and MIME type and use the same size limit and bounded file-operation admission as gRPC.
  Keep its document content and CSP intact. HTTP supports native fragment links and large documents; sandboxed blob links fail, and browsers limit data URL navigation sizes.
  Rendered HTML runs its scripts in a frame sandboxed without `allow-same-origin`, so the document cannot reach the app's DOM, storage, or session cookie.
  Raw document responses also enforce that sandbox on direct navigation; every preview response disables caching and outgoing referrers.
  The app's authorization request sends only its origin as Referer for paired-device authentication; this fallback applies only to the preview's GET and HEAD requests.
  Every frame request uses a random preview grant bound to that origin's authority and the connection's cancellation state, without requiring a sandboxed document to send cookies or referrers.
  Grants expire after 30 minutes, are invalidated when the device or listener is revoked, and have bounded per-device and global retention.
  Missing files and unavailable grants produce readable error pages.
  The shelf's Restore original file control opens a fresh preview; links opened in a new window retain Return to Mimux and Restore original controls around the sandboxed document.
  The service worker sends API navigations directly to the network, including errors, without substituting the offline app shell.
  It preserves preview navigation destinations so new windows retain their controls after a forwarded fetch.
  Rendered Markdown drops raw HTML. Absolute web links open externally; in-document anchors scroll the pane without changing the app URL.
  Relative file links open in the same viewer. Relative paths resolve against the displayed file's directory, including `..` and percent-encoded filenames; URL queries and fragments are excluded from file reads.
  Each rendered Markdown document loads at most 16 distinct relative images through the shared file-read query. Repeated paths share an object URL, revoked when that rendered document is replaced or dismissed. Images beyond the limit stay as alt text; unavailable images retain their alt text.
  Root-relative URLs, network-path references, and unsupported schemes remain inert.
- Text previews wrap in Rust rather than CSS, so every visual row has the same height and only rows near the viewport mount.
  The measuring probe and the rows must share typography. Line numbers are generated content, which keeps row text equal to the source.
  Text size and wrapping are stored per browser. With wrapping off, each logical line stays intact and the pane scrolls horizontally; changing either preference preserves the first visible logical line.
  Exceptionally long lines still wrap with a visible notice. Both modes cap visual-row bytes so whitespace and zero-width text cannot bypass virtualization.

## Verify the affected behavior

Use `just test -p mimux-application files::` for application feedback and `just test -p mimux-infra --test directory_listing` for directory listing with the database adapter.
Use the [gRPC endpoint tests](../../crates/mimux-server/tests/grpc_endpoints.rs) for the process boundary.
For route, DOM, or lifecycle changes, follow the browser gate in [Verification](verification.md).
That guide also owns the required finishing commands.
For the terminal-output path into file previews, continue with [Terminal feature](terminal.md).
