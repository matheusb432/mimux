# Files feature

Files spans browser routes, application operations, server admission, and filesystem adapters.
Use this map for browsing, search, previews, and uploads, then follow the relevant [backend](backend.md) or [client](client.md) guide.

## Source owners

| Change | Source |
| -- | -- |
| Directory URLs and Back/Forward | [Route adapter](../../crates/mimux-browser/src/app/files_route_view.rs) and [route values](../../crates/mimux-browser/src/views/files/files_route.rs) |
| Profile scope, query identity, pages, and invalidation | [View state](../../crates/mimux-browser/src/views/files/files_view_state.rs), [directory pages](../../crates/mimux-browser/src/views/files/directory_pages.rs), and [queries](../../crates/mimux-browser/src/views/files/api.rs) |
| Rows, breadcrumbs, and preview presentation | [File browser](../../crates/mimux-browser/src/views/files/ui/file_browser.rs) and [viewer](../../crates/mimux-browser/src/views/files/ui/file_viewer.rs) |
| Preview kinds, text content types, token ranges, and Markdown links every client shares | [Preview rules](../../crates/mimux-models/src/file_preview.rs) and [token decoding](../../crates/mimux-wire/src/grpc/syntax_highlight.rs) |
| Browser sort preference and controls | [Sort policy](../../crates/mimux-browser/src/views/files/sort_order.rs), [preference](../../crates/mimux-browser/src/views/files/sort_order_storage.rs), and [sort dialog](../../crates/mimux-browser/src/views/files/ui/file_sort_dialog.rs) |
| Listing order, cursors, and entry classification | [List directory](../../crates/mimux-application/src/files/list_directory.rs) and [Files vocabulary](../../crates/mimux-application/src/files.rs) |
| Search traversal, ranking, and partial results | [Search operation](../../crates/mimux-application/src/files/search_files.rs) and [search model](../../crates/mimux-models/src/files.rs) |
| Read and ordinary-upload constraints | [Read](../../crates/mimux-application/src/files/read_file.rs), [preview images](../../crates/mimux-application/src/files/read_file/preview_image.rs), [upload](../../crates/mimux-application/src/files/upload_file.rs), and [validated values](../../crates/mimux-models/src/files.rs) |
| Project destinations and collision handling | [Upload directory](../../crates/mimux-models/src/project/upload_directory.rs), [project upload](../../crates/mimux-application/src/files/upload_project_file.rs), and [storage](../../crates/mimux-infra/src/fs/project_upload.rs) |
| Uploads into another host's project | [Remote project upload](../../crates/mimux-application/src/files/upload_remote_project_file.rs), [its port](../../crates/mimux-application/src/ports/remote_host_client.rs), and [the SSH forwarder](../../crates/mimux-infra/src/ssh.rs) |
| Reads and terminal-session listings on another host | [The server's relay](../../crates/mimux-server/src/grpc/host_forward.rs), [its reply contract](../../crates/mimux-wire/src/host_forward.rs), [the SSH forwarder](../../crates/mimux-infra/src/ssh.rs), and [the host's `mimux forward`](../../crates/mimux-cli/src/forward.rs) |
| Upload selection and confirmation | [Picker](../../crates/mimux-browser/src/shared/ui/file_picker.rs), [upload flow](../../crates/mimux-browser/src/views/files/upload_file.rs), [batch decisions](../../crates/mimux-browser/src/views/files/upload_file/batch.rs), and [terminal entry point](../../crates/mimux-browser/src/views/terminal/ui/terminal_quick_upload.rs) |
| Native drops and picks | [Drop decisions and feedback](../../crates/mimux-gui/src/window_shell/uploads.rs) and [their uploads](../../crates/mimux-gui/src/desktop/uploads.rs) |
| Pasted path escaping | [Shell-escaped paths](../../crates/mimux-models/src/terminal/pasted_path.rs), shared by the browser and mimux-gui |
| Browser upload transport and progress | [Streamed upload](../../crates/mimux-client/src/streamed_upload.rs), [its tonic-web contract test](../../crates/mimux-client/tests/streamed_upload.rs), [the resumable upload steps and retries](../../crates/mimux-client/src/resumable_upload.rs), and [the browser's upload driver](../../crates/mimux-browser/src/views/files/upload_file/api.rs) |
| Resumable upload sessions, their bounds, and staging | [Session table](../../crates/mimux-application/src/files/upload_sessions.rs), its create, append, get, commit, and delete operations beside it, [chunk and ID values](../../crates/mimux-models/src/files/upload_session.rs), [staging adapter](../../crates/mimux-infra/src/fs/upload_staging.rs), and [RPC translation](../../crates/mimux-server/src/grpc/files/upload_sessions.rs) |
| Protocol, admission, and filesystem effects | [gRPC adapter](../../crates/mimux-server/src/grpc/files.rs), [admission](../../crates/mimux-server/src/file_operations.rs), and [filesystem adapters](../../crates/mimux-infra/src/fs.rs) |

## Browsing and uploads

Profiles select home-directory or ordered-project scope; projects supply roots, ignore settings, and upload destinations.
The app retains the active profile, project catalog, and file-scope queries; their source owns refresh timing.
Mutations invalidate affected queries immediately.
Directory paths and optional project context live in the URL; search and preview selection live in the view.
[Shared filesystem navigation](../../crates/mimux-browser/src/shared/ui/file_system_browser.rs) preserves the [host path root](../../crates/mimux-models/src/host_path.rs) for Unix directories, Windows drives, and network shares.
An unresolved root must not offer home-directory uploads.
Profile changes reload listings in place without navigation because hidden workspace views remain mounted.

Hidden-file filtering applies before pagination and traversal and composes with project ignore rules.
[Git ignore rules](../../crates/mimux-infra/src/fs/project_file_visibility.rs) pick up edits to `.gitignore` within seconds. A directory is hidden when a scan of its tree completes within the scan limit and confirms that every file is ignored.
The browser preference participates in request and cache identity across profiles.
Explicit paths remain readable; opening a hidden directory filters its children.
Listing and search share classification for symlinks and missing metadata.
Listings order directories first, then lowercase name, then original name.
Files options and System settings share a browser-local sort preference for loaded directory entries, using names or available modified timestamps.
Grouping applies before the selected order; unavailable timestamps follow dated entries within each group.
New pages are sorted with retained entries without changing requests or cursors; search retains relevance order and profile roots retain their configured order.
Cursors bind the canonical directory and project settings without requiring the previous entry to remain present.
Search does not descend into symlink directories and reports incomplete results when bounds or unavailable locations interrupt traversal.
Search responses send each root once and entries only their root index, relative path, and kind; [the browser](../../crates/mimux-browser/src/views/files/api/search_files.rs) derives paths and names, and a changed query cancels the search in flight, aborting its request.

All mounted views share the listing generation.
Changes to roots, filtering, upload destinations, or project availability discard retained pages and search results, including hidden contexts.
[File-read queries](../../crates/mimux-browser/src/views/files/read_file.rs) are shared with terminal quick-read and keyed by host, path, and extent; paths opened from a terminal read on the session's machine, along with their Markdown images and links.
Previews read with the [shared bounds](../../crates/mimux-models/src/file_preview.rs) and offer the whole file, or full resolution, only on request; Markdown images read the same previews.
Refetches send the version of a bounded set of recent reads, so an unchanged file costs no bytes.
Rendered HTML runs from this machine's preview server, so another host's HTML previews as source.
Keep query identity, retained pages, and invalidation aligned.

## Reads and versions

Reads bound metadata size and bytes read.
A read with [preview bounds](../../crates/mimux-wire/proto/mimux/v1/file_service.proto) sends only what a preview shows: the start of longer text, raster images scaled down to the bound's edge, and no bytes of audio, archives, or other content no preview shows, so their size need not fit the whole-read cap.
The filename determines whether a file is an image or audio. [Other files](../../crates/mimux-application/src/files/read_file.rs) are treated as text unless the filename suggests a binary format and the first bytes contain a NUL. Requiring both avoids misclassifying text files such as `.sql` and `.ts`.
Every read reports the file's size and a version from its modification time and size; a request naming the version it holds is answered unchanged without data.
A host whose Mimux predates preview bounds reads the whole file, and clients treat a response without a data kind as whole.
[Absolute paths](../../crates/mimux-models/src/files.rs) enter read requests and working-directory ports as checked values; directory requests retain their owned UTF-8 path buffer.

## Project uploads

Uploads use validated paths, names, and bytes and require atomic creation without overwriting a file.
Project uploads carry the project ID and, when the client showed the destination for confirmation, that destination; the application resolves the current setting and rejects a changed one.
Callers that show no destination, such as native clients, omit it and upload into the current destination.
They create the destination on first upload and number duplicate filenames; opening an absent destination is read-only.
An upload naming a configured host runs `mimux project upload <project> - --name=<name> --json` there over SSH with the bytes on its input, so that host's Mimux resolves its own project and destination; it takes no confirmation.
The forwarder reads the stored path from that JSON report and recognizes a host whose Mimux predates the command by exit status 2 without the `"mimux: "` error prefix, so keep the command's arguments, report, and error prefix compatible.
The browser's uploads stay on this machine, except the terminal's quick upload from a session on another host, which forwards the whole file into that host's copy of the session's project; its dialog names the project and host instead of a folder, since that host resolves the folder.

A read or terminal folder listing for a configured host runs `mimux forward <method>` on that host over SSH. It sends the request on standard input with the host field cleared. The remote server handles the request like a local one and returns either the response or the status with details, so callers see the remote server’s errors.
`mimux forward` refuses requests that name a host, so a relay never chains.
A session's listing keeps subfolders and only the files its project's [quick-read policy](../../crates/mimux-models/src/project/quick_read.rs) allows, and a project that disables quick-read refuses it, as [terminal paths](terminal/activity.md#activity-and-quick-read) resolve.
Files dropped on mimux-gui's terminals upload into the session's own machine, as [its guide](../gui/input.md#uploading-files) describes.
Uploads under `.mimux` preserve existing `.gitignore` text and ensure its final rule is `*`.
The project uploads route bypasses Git filtering within that destination.

## Resumable browser uploads

The browser's picker takes several files in one pick and sets no type filter, so iOS keeps offering its photo library, camera, and Files.
Every selected file must pass the upload constraints for the selection to proceed. For a multi-file selection, the error toast names the offending file. A single dialog confirms the selection and, for multiple files, lists each file and its size, the total size, and the destination.
The browser uploads files in sequence using [resumable upload sessions](../../crates/mimux-wire/proto/mimux/v1/file_service.proto). It sends each chunk as a `Blob` slice after a client-encoded gRPC-Web prefix, keeping the file bytes out of WebAssembly memory. The dialog shows the total bytes sent and the file currently uploading.
When selected filenames repeat, a project destination keeps the names as submitted and numbers duplicates on commit. For other folders, the browser uses the server’s numbering rules to rename duplicates before confirmation. An upload to such a folder still fails if the resulting name already exists there, just as it does for a single file.
A session checks its destination when created and again on commit, which keeps the ordinary upload's naming, overwrite, confirmation, and numbering rules.
A chunk is written only where the staged bytes end and every append returns the staged length, so a chunk retried after a lost response is never written twice.
After a lost connection the browser waits with backoff, cut short when the page returns to the foreground, asks the server how much it staged, and continues from there; [the shared steps](../../crates/mimux-client/src/resumable_upload.rs) own retry limits and which failures retry.
Files uploaded before a failure stay uploaded, and the dialog names the file that failed. Retry continues that file’s session before moving on to the remaining files. Closing the dialog deletes the failed file’s session and leaves the listing refreshed for the completed uploads. Quick upload shows the paths of those files for copying.
A server whose Mimux predates sessions receives the file in one request, whose [timeout](../../crates/mimux-client/src/lib.rs) grows with its size.
Sessions live in the server process and [stage their bytes](../../crates/mimux-infra/src/fs/upload_staging.rs) under its data root. The server empties the staging area at startup. [The session table](../../crates/mimux-application/src/files/upload_sessions.rs) sets device and server limits and the idle lifetime, and removes expired sessions on each session request.
Commit moves the durably written staged file into place by hard link, or by copy onto another filesystem, and keeps it when the destination refuses it.
Sessions only target this machine; uploads into another host's project keep forwarding whole files.
Upload constraint retries and failure completions must leave a disposed view untouched.
Files' toast names one uploaded file or counts several.
The terminal's quick upload confirms with either Upload, which lists the uploaded paths to copy, or Upload and paste, which pastes them into the active terminal and focuses it; one path copies as it is and pastes shell-escaped, and several copy and paste shell-escaped and separated by spaces.
`just e2e-upload-batch` checks picks of several files in headless WebKit and Chromium at the iPhone 11's size; [its runner](../../benchmarks/browser/src/bin/upload_batch_check.rs) describes what it covers.

## Preview zoom

[Image and Markdown previews](../../crates/mimux-browser/src/views/files/ui/file_viewer.rs) zoom with pinches and Ctrl+wheel, keeping the gesture's focus in place; images also toggle on double tap.
Markdown reflows at every scale, and the shelf header shows the scale as a reset control while zoomed.
Zoom belongs to the open preview and resets when it closes or changes file or mode.
[Source previews](../../crates/mimux-browser/src/views/files/ui/source_preview.rs) map pinches onto the saved text size, previewing with a transform until release because re-wrapping replaces the touched rows.
Rendered HTML frames receive their own touches and do not zoom.

## Audio playback

[Inline playback](../../crates/mimux-browser/src/views/files/audio_playback.rs) adds a separate play/pause action to playable audio in directory and search rows.
The full-screen [audio viewer](../../crates/mimux-browser/src/views/files/ui/file_viewer.rs) plays this machine's files from the same range URL, so it loads only what the player requests; another host's audio is read whole.
Unplayable audio falls back to the download offer, which loads the file only when asked.
Start the media element from the tap handler before awaiting work, and fetch only the selected file.
Keep one track active per listing and release it on navigation, filtering, preview opening, backgrounding, and unmount.
The app sends origin-only referrers so native media requests use the existing paired preview authorization.
[HTTP byte ranges](../../crates/mimux-server/src/http/file_preview/byte_range.rs) support native media loading and seeking within the existing file-read bounds.

## HTML and Markdown previews

[Opening a preview](../../crates/mimux-browser/src/views/files/open_file_preview.rs), [HTTP delivery](../../crates/mimux-server/src/http/file_preview.rs), and [preview tests](../../crates/mimux-server/tests/file_previews.rs) own HTML authorization and navigation.
Preserve document bytes and CSP.
Resolve relative assets within the original canonical directory and its subdirectories; deny canonical paths outside it, including symlink targets.
Reads use bounded file admission and the file-read size limit.

HTML runs in a frame sandboxed without `allow-same-origin`; direct document navigation enforces the same isolation.
Preview responses disable caching and outgoing referrers.
The authorization request sends only the app origin as Referer; that fallback applies only to preview GET and HEAD requests.
Frame requests use random grants bound to the origin's authority and connection cancellation state, without requiring document cookies or referrers; a grant mounted by a page another computer served also lets that page embed the frame.
Mounted responses allow opaque-origin scripts to fetch assets within their authorized directory, including Web Audio buffers.
Both preview containers, and [app frames](apps.md#places-and-frames), delegate playback through the same frame permissions and load [the audio-session setup](../../crates/mimux-browser/pwa/audio-session.js) in the outer page, because WebKit ignores playback-session changes inside opaque frames.
Keep grants expiring, bounded, and invalidated by device or listener revocation; [grant storage](../../crates/mimux-server/src/connections/file_previews.rs) owns their current limits.
[Local app frames](apps.md#grants-and-the-proxy) share this isolation and viewer page with grants of their own.
Missing files or grants produce readable errors.
Restore original file creates a fresh preview; new-window navigation retains Return to Mimux and Restore original controls.
The [service worker](../../crates/mimux-browser/pwa/sw.js) forwards API navigation, destinations, and errors without substituting the offline shell.

[Markdown rendering](../../crates/mimux-browser/src/views/files/markdown_html.rs), [shared link rules](../../crates/mimux-models/src/file_preview/markdown.rs), and [the pane](../../crates/mimux-browser/src/views/files/ui/markdown_preview.rs) drop raw HTML and leave unsupported schemes, root-relative URLs, and network-path references inert.
Web links open externally; document anchors scroll without changing the app URL.
Relative files and images resolve against the displayed file's directory, including `..` and encoded filenames; queries and fragments do not participate in reads.
Image loading is bounded; repeated paths share object URLs, revoked when the document changes or closes.
Unavailable or excess images retain alt text.

## Text previews

[File-read results](../../crates/mimux-browser/src/views/files/read_file.rs) retain one UTF-8 text buffer and its validated tokens, shared with [source documents](../../crates/mimux-browser/src/views/files/source_document.rs).
Keep original bytes available for downloads, including when invalid UTF-8 needs lossy preview text.
A preview of longer text shows its start with the shown and total sizes and a Load full file action.

[Source layout](../../crates/mimux-browser/src/views/files/source_layout.rs) and [source preview](../../crates/mimux-browser/src/views/files/ui/source_preview.rs) own wrapping and virtualization.
Wrap in Rust with fixed row heights and mount only nearby rows; measuring probes and rows must share typography.
Line numbers use generated content so copied row text equals the source.
Persist text size and wrapping per browser, preserving the first visible logical line when either changes.
Unwrapped lines scroll horizontally; exceptionally long lines wrap with a notice.
Cap visual-row bytes in both modes, including whitespace and zero-width text.

[Highlighting](../../crates/mimux-ast-parser/src/language.rs), [capture mapping](../../crates/mimux-ast-parser/src/highlight.rs), [token decoding](../../crates/mimux-wire/src/grpc/syntax_highlight.rs), and [token ranges](../../crates/mimux-models/src/file_preview/syntax_tokens.rs) own supported languages and ranges.
Unsupported, oversized, or malformed highlighting falls back to plain text.

## Native previews

[mimux-gui’s session files](../../crates/mimux-gui/src/session_files.rs) use the window’s runtime to call `ReadFile` on the session’s machine. Reads request text up to the display limit and images in full. [The native preview](../../crates/mimux-gui/src/file_preview.rs) applies the shared [preview rules](../../crates/mimux-models/src/file_preview.rs). HTML appears as highlighted source, long text shows its beginning, and audio and other content without a text type have no preview.
Use the response’s data kind to tell whether the file continues. The server ends a truncated text response at a character boundary, which can fall short of the byte limit.
Like the browser’s source preview, the native preview splits lines that exceed the row limit. This bounds layout work because the text view treats each line as a paragraph. It also displays U+0000 as U+2400 because the text view rejects U+0000.
[Markdown runs](../../crates/mimux-gui/src/file_preview/markdown.rs) convert documents within the shared rendering bound into styled text with link targets and anchors, following the browser's raw-HTML and link rules.
[The preview view](../../crates/mimux-gui/src/file_preview_view.rs) draws them without chrome; it scrolls to anchors itself and reports web and file links to its owner.
Open in app on another host's file reads it whole through the same relay with [session files](../../crates/mimux-gui/src/session_files.rs) and opens a local copy, as [the GUI guide](../gui/input.md#paths-in-the-terminal) describes; a reply holding less than the whole file is refused.

## Verification

Use `just test -p mimux-application files::` for application feedback and `just test -p mimux-infra --test integration directory_listing::` for directory behavior.
[gRPC file](../../crates/mimux-server/tests/grpc_endpoints/files.rs) and [project upload](../../crates/mimux-server/tests/grpc_endpoints/project_uploads.rs) tests, [upload session tests](../../crates/mimux-server/tests/upload_sessions.rs), and preview tests verify process contracts; `just bench-upload-resume` sends 100 MiB through the browser's dialog over a throttled uplink that drops twice and reports the bytes sent; [remote host tests](../../crates/mimux-server/tests/remote_hosts.rs) verify forwarded uploads against a stubbed `ssh`, and [GUI file preview tests](../../crates/mimux-gui-tests/tests/file_preview.rs) read invented files through a real server into native previews and copy another host's files through a stubbed `ssh`.
Use [Verification](verification.md) for browser checks and [Terminal](terminal/activity.md#activity-and-quick-read) for terminal-detected files.
