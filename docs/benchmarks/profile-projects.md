# Profile project editor rendering

Run `just bench-profile-projects --update` to record a local baseline, then `just bench-profile-projects` to compare a changed release client.
Reports live in `.artifacts/benchmarks/profile-projects/{baseline,current}.json`.
The runner rejects missing or incompatible baselines before measuring; `--update` replaces the baseline atomically after successful measurement.
Archive an old baseline first when its measurements need to survive replacement.

[The runner](../../benchmarks/browser/src/bin/profile_projects_report.rs) owns workload identity, catalog sizes, warmups, sample counts, and report compatibility.
It opens the production profile editor in fresh Chromium phone contexts and exercises removal, addition, and grip drags in both directions.
Use `--launches` to adjust the independent launch count.
[Browser benchmark support](../../benchmarks/browser/src/profile_projects.rs) owns navigation, touch pointer paths, and animation settling.

Only the rendering window is measured: immediately before pointerdown through completed transitions and two quiet animation frames after pointerup, including list motion started by swipe completion.
Server startup, catalog loading, scrolling, input geometry discovery, assertions, saving, and reporting are outside that window.
The editor changes a local draft, so measured actions do not persist changes or wait for an RPC.

The report retains raw samples.
Browser Performance counters measure style and layout work; Chromium timeline events measure paint CPU work.
Their sum is rendering CPU work per gesture, averaged within each launch; scripting is reported separately.
These values do not measure input latency, GPU execution, physical display latency, or allocation traffic.
Browser version, viewport, workload, host, and release toolchain participate in baseline compatibility.

Input uses synthetic touch pointer events through production handlers.
When changing gesture behavior, inspect pointer capture, immediate grip activation, visible insertion preview, cancellation, and committed order in an isolated client.
Check saved membership and order through Terminal and Files.
Evaluated JavaScript covers animation settling, row positions between paints, and clipped action hit areas because playwright-rs lacks those browser APIs.
Input uses its mouse, pointer dispatch, and CDP bindings; measurement uses Chromium's Performance and Tracing domains.
