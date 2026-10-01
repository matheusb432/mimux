# Profile project editor rendering

Run `just bench-profile-projects --update` to record a local baseline, then
`just bench-profile-projects` to compare a changed release client. Reports live in
`.artifacts/benchmarks/profile-projects/{baseline,current}.json`. The runner rejects
missing or incompatible baselines before measuring; `--update` prints an existing
compatible baseline for reference and replaces any baseline atomically.

The workload opens the production profile editor with 6 or 30 catalog projects,
leaving one project available. Each fresh Chromium phone context warms up four
gestures, then records 24 gestures: left swipe to remove, left swipe to add, grip
drag down two rows, and grip drag back up. Three independent launches, or the
count passed with `--launches`, run each catalog size. Fixtures, navigation, touch pointer paths, and animation settling
are shared with the focused browser contracts in `mimux-e2e`.

Only the rendering window is measured: immediately before pointerdown through the
completed transitions and two quiet animation frames after pointerup. Settling
also includes list-placement transitions started by swipe completion. Server startup,
catalog loading, scrolling into view, input geometry discovery, assertions,
saving, and report generation are outside that window. The editor changes a local
draft, so the measured actions do not persist anything or wait for an RPC.

The report preserves every gesture's raw sample. Browser Performance counters
provide style recalculation and layout duration/counts; Chromium timeline events
provide paint CPU duration. Their sum is reported as rendering work per gesture,
averaged within each launch. Renderer scripting is reported separately. These values are
CPU work, not gesture duration or input latency; they do not measure GPU execution,
physical display latency, or allocation traffic. Browser version, viewport,
workload, host, and release toolchain are part of baseline compatibility.

Input uses synthetic touch pointer events through the real component handlers.
The focused WebKit rendering contract additionally uses real mouse input to verify
pointer capture, immediate grip activation, visible insertion preview,
cancellation, and committed order. The profile journey verifies saved membership
and order through Terminal and Files.

Evaluated JavaScript is limited to animation settling, sampling row positions
between paints, and measuring the clipped action's hit area. Playwright Rust has
no bindings for those browser APIs. Input uses its mouse, pointer dispatch, and
CDP bindings; the measurements use Chromium's Performance and Tracing domains.

## Rendering changes

The baseline already contains immediate grip dragging, left-only swipes, and live
insertion previews. It measures the cost before the rendering optimizations.

- Swipe pills changed layout width on every move. During a swipe, the pill now
  keeps a fixed layout width and clips its visible area; its icon moves with a
  transform. On release, its layout box fits the revealed button again. Layout
  and paint containment keep this work inside the swipe viewport.
- Every row listened to every global pointer move and release. These listeners
  now exist only while that row has an active gesture.
- The insertion preview notified all rows on every pointer move, including moves
  within the same slot. It now publishes only destination changes. Position and
  gesture-state memos avoid repeating unchanged row work.
- Catalog projection cloned the catalog and both result lists. It now borrows the
  catalog, memoizes the selected and available lists separately, and borrows the
  drag order snapshot.
- Generic reorder animation replayed movement already shown by the live preview.
  It now resets its position tracking during the preview. Drag geometry includes
  row separators, so preview and dropped positions agree.

These changes are measured together; the report does not attribute a timing
percentage to an individual change.

The current workload is v2: swipes arm at 50% and animate to completion before
changing membership. Its settling helper also waits for subsequent list motion.
The two workloads are intentionally incompatible, so `--update` replaces a v1
`baseline.json`; archive it first to keep it.

## Historical v1 comparison, 2026-09-20

Each side includes three browser launches per catalog size and 18 measured
samples per action. An initial calibration varied substantially between launches;
its unchanged repeat was more consistent and became the comparison baseline.
The original calibration, repeated baseline, and candidate samples remain in the
ignored artifact directory.

Rendering CPU work per gesture, using the runner's nearest-rank p50:

| Catalog size | Action | Before (ms) | After (ms) | Reduction |
| --- | --- | ---: | ---: | ---: |
| 6 | Remove | 7.158 | 6.015 | 16.0% |
| 6 | Add | 6.958 | 6.082 | 12.6% |
| 6 | Drag down | 6.924 | 6.223 | 10.1% |
| 6 | Drag up | 6.986 | 6.180 | 11.5% |
| 30 | Remove | 8.903 | 7.429 | 16.6% |
| 30 | Add | 8.586 | 7.188 | 16.3% |
| 30 | Drag down | 7.213 | 6.600 | 8.5% |
| 30 | Drag up | 7.210 | 6.834 | 5.2% |

Swipes fell from 11 layout passes to 2. At 30 projects, swipe layout CPU work fell
from 2.1-2.4 ms to 0.6 ms. Style work increased by about 0.3 ms, while total
rendering work decreased. Scripting for the 6-project swipe cases increased by
0.06-0.16 ms; 30-project drag scripting decreased from about 6.8-6.9 ms to 5.7 ms.
The reduced layout work and corrected drop behavior justify those small costs.

The 30-project downward-drag p95 remained effectively unchanged (7.846 ms versus
7.854 ms). The initial calibration and a baseline outlier also limit tail-latency
claims. A clustered bootstrap of launch and gesture samples put the approximate
95% interval for the 30-project median rendering savings above zero in all four
cases, with the smallest lower bound about 0.07 ms. Three launches are a local
comparison, not evidence of a universal device-level speedup.

Verification passed: `just fmt`, `just check`, 820 host tests, all 15 ordinary
WebKit E2E journeys, all 11 WebKit rendering contracts, and the two focused
Chromium contracts covering editor rendering and native touch capture. The
separately repaired terminal-input journey selector excludes the hidden project
dialog's duplicate heading.
