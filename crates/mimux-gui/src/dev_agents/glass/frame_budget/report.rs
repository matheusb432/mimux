//! What [the frame budget scene](super)'s records show: the main thread's time for the terminal in
//! each frame, each render thread draw's time and where it went, the GPU's time for it, and the
//! window's frame clock cycles and presentations, summed into one report.
//!
//! A snapshot is the terminal canvas taking the newest frame within GTK's snapshot, from
//! [`SnapshotStage::Started`] to [`SnapshotStage::Built`]: the wait for a frame of the shown
//! geometry and the texture GSK draws. It is the main thread's time for the terminal in a frame. A
//! draw is the render thread drawing one frame, from [`RenderStage::Started`] to
//! [`RenderStage::Published`]; its time splits into the segments between consecutive stages. A
//! cycle is one turn of the window's frame clock, from its `before-paint` signal to its
//! `after-paint` signal: GTK's tick callbacks, layout, snapshot, which holds the canvas's
//! snapshot, and GSK's rendering of the window. A presented cycle missed refreshes when its
//! presentation lies two or more refresh intervals after the previous presented cycle's.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fmt::Write as _,
};

use mimux_terminal_renderer::opengl::{DrawStage, GlassSlot, GlassStep};
use serde::Serialize;

use super::input_latency::{OutputDrawn, OutputTaken};
use crate::frame_probe::RenderStage;

pub(super) const SEGMENT_COUNT: usize = Segment::ALL.len();
/// The stages a GL timestamp marks on the GPU in every draw; the GPU's spans run between
/// consecutive ones. The [passes](GpuPass) within them are marked too.
pub(super) const GPU_MARKS: [RenderStage; 6] = [
    RenderStage::TargetBound,
    RenderStage::Drawn(DrawStage::CellsUploaded),
    RenderStage::Drawn(DrawStage::CellPassesDrawn),
    RenderStage::Drawn(DrawStage::CustomShadersDrawn),
    RenderStage::Drawn(DrawStage::GlassDrawn),
    RenderStage::Drawn(DrawStage::Copied),
];
pub(super) const GPU_SPAN_COUNT: usize = GPU_MARKS.len() - 1;
/// What each GPU span holds.
const GPU_SPAN_NAMES: [&str; GPU_SPAN_COUNT] =
    ["uploads", "cell_passes", "custom_shaders", "glass", "copy"];
const MICROSECONDS_PER_SECOND: f64 = 1_000_000.0;
const NANOSECONDS_PER_MICROSECOND: u64 = 1_000;

/// A part of a draw's render-thread time, ending at a stage of the frame.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Segment {
    /// Checking a released texture's fences and binding it as the frame's target.
    BindTarget,
    /// Freeing closed tabs' images and taking linked custom shaders.
    Prepare,
    /// Rebuilding the damaged rows: shaping, and rasterizing glyphs the atlases lack.
    Rebuild,
    /// Laying the frame out and uploading new glyphs into the atlas textures.
    AtlasUpload,
    /// Uploading the cells.
    CellUpload,
    /// The cell passes' GL calls.
    CellPasses,
    /// The custom shaders' GL calls.
    CustomShaders,
    /// The glass passes' GL calls.
    Glass,
    /// Copying the offscreen target into the frame's texture.
    Copy,
    /// Restoring the GL state and reading the driver's errors.
    DrawFinish,
    /// What follows the draw: the cursor's blink and the shader's next frame.
    AfterRender,
    /// Handing the frame's GPU work off, waiting for the GPU to finish it where the driver
    /// needs that, and exporting or reading it back.
    Finish,
    /// Putting the frame in the slot and waking the main thread.
    Publish,
}

/// The coarse parts of a draw the report sums segments into.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum DrawPart {
    /// Rebuilding the cells: shaping and glyph rasterization.
    Cells,
    /// Submitting GL work: uploads, cell passes, custom shaders, glass, and the copy.
    Gl,
    /// Handing the frame's GPU work off, waiting for the GPU to finish it where the driver
    /// needs that, and exporting or reading it back.
    GpuWait,
    /// Binding the frame's texture, after the previous frame's GPU work where the frame handed
    /// off without waiting for it, and handing the frame to the main thread.
    Handoff,
    /// The render thread's work after drawing.
    Other,
}

impl Segment {
    pub(super) const ALL: [Self; 13] = [
        Self::BindTarget,
        Self::Prepare,
        Self::Rebuild,
        Self::AtlasUpload,
        Self::CellUpload,
        Self::CellPasses,
        Self::CustomShaders,
        Self::Glass,
        Self::Copy,
        Self::DrawFinish,
        Self::AfterRender,
        Self::Finish,
        Self::Publish,
    ];

    /// The segment that ends at `stage`; none for the draw's start.
    pub(super) const fn ending_at(stage: RenderStage) -> Option<Self> {
        Some(match stage {
            RenderStage::Started => return None,
            RenderStage::TargetBound => Self::BindTarget,
            RenderStage::Prepared => Self::Prepare,
            RenderStage::CellsRebuilt => Self::Rebuild,
            RenderStage::Drawn(DrawStage::AtlasesSynced) => Self::AtlasUpload,
            RenderStage::Drawn(DrawStage::CellsUploaded) => Self::CellUpload,
            RenderStage::Drawn(DrawStage::CellPassesDrawn) => Self::CellPasses,
            RenderStage::Drawn(
                DrawStage::CustomShaderDrawn { .. }
                | DrawStage::ShaderOutputCopied
                | DrawStage::CustomShadersDrawn,
            ) => Self::CustomShaders,
            RenderStage::Drawn(DrawStage::GlassStepDrawn { .. } | DrawStage::GlassDrawn) => {
                Self::Glass
            }
            RenderStage::Drawn(DrawStage::Copied) => Self::Copy,
            RenderStage::Drawn(DrawStage::Finished) => Self::DrawFinish,
            RenderStage::Rendered => Self::AfterRender,
            RenderStage::Finished => Self::Finish,
            RenderStage::Published => Self::Publish,
        })
    }

    pub(super) const fn index(self) -> usize {
        self as usize
    }

    const fn part(self) -> DrawPart {
        match self {
            Self::BindTarget | Self::Publish => DrawPart::Handoff,
            Self::Prepare | Self::Rebuild => DrawPart::Cells,
            Self::AtlasUpload
            | Self::CellUpload
            | Self::CellPasses
            | Self::CustomShaders
            | Self::Glass
            | Self::Copy
            | Self::DrawFinish => DrawPart::Gl,
            Self::Finish => DrawPart::GpuWait,
            Self::AfterRender => DrawPart::Other,
        }
    }

    fn name(self) -> String {
        serde_json::to_value(self)
            .ok()
            .and_then(|value| value.as_str().map(str::to_owned))
            .unwrap_or_default()
    }
}

/// A pass within a GPU span whose own time a draw marks: one custom shader, the copy of the
/// shaders' held output, or one step of a glass slot's blur.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(super) enum GpuPass {
    CustomShader { pass: usize },
    HeldShaderOutputCopy,
    Glass { slot: GlassSlot, step: GlassStep },
}

impl GpuPass {
    /// The pass that ends at `stage`; none for the stages that end the draw's spans.
    pub(super) const fn ending_at(stage: RenderStage) -> Option<Self> {
        match stage {
            RenderStage::Drawn(DrawStage::CustomShaderDrawn { pass }) => {
                Some(Self::CustomShader { pass })
            }
            RenderStage::Drawn(DrawStage::ShaderOutputCopied) => Some(Self::HeldShaderOutputCopy),
            RenderStage::Drawn(DrawStage::GlassStepDrawn { slot, step }) => {
                Some(Self::Glass { slot, step })
            }
            _ => None,
        }
    }

    /// Names the pass, as `custom_shader_0`, `held_shader_output_copy`, `glass_strip_blur`, or
    /// `glass_pane_2_draw_back`.
    fn name(self) -> String {
        match self {
            Self::CustomShader { pass } => format!("custom_shader_{pass}"),
            Self::HeldShaderOutputCopy => "held_shader_output_copy".to_owned(),
            Self::Glass { slot, step } => {
                let slot = match slot {
                    GlassSlot::Strip => "strip".to_owned(),
                    GlassSlot::Pane { index } => format!("pane_{index}"),
                };
                let step = match step {
                    GlassStep::Downscaled => "downscale",
                    GlassStep::Blurred => "blur",
                    GlassStep::DrawnBack => "draw_back",
                };
                format!("glass_{slot}_{step}")
            }
        }
    }
}

/// Whether a GL timestamp marks `stage` on the GPU.
pub(super) fn marks_gpu(stage: RenderStage) -> bool {
    GPU_MARKS.contains(&stage) || GpuPass::ending_at(stage).is_some()
}

/// The canvas taking a frame within one of GTK's snapshots, on the main thread.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct SnapshotRecord {
    /// The frame clock's counter of the cycle the snapshot ran in.
    pub(super) frame: i64,
    /// Taking the newest frame, the wait for one of the shown geometry included, in microseconds.
    pub(super) take_us: u64,
    /// Building the texture GSK draws, in microseconds; 0 when no new frame came.
    pub(super) build_us: u64,
    /// The main thread's CPU time over the snapshot, in microseconds.
    pub(super) cpu_us: u64,
    /// How long the main thread waited for a CPU while runnable over the snapshot, in
    /// microseconds.
    pub(super) runqueue_us: u64,
    /// Whether the snapshot took a new frame, rather than showing the last one again.
    pub(super) took_frame: bool,
    /// How many snapshots in a row the frame the canvas showed trailed the window's geometry by.
    pub(super) trail: u32,
}

impl SnapshotRecord {
    pub(super) const fn wall_us(&self) -> u64 {
        self.take_us + self.build_us
    }

    /// The wall time the main thread neither ran nor waited for a CPU: it was blocked, as while
    /// waiting for a frame.
    pub(super) const fn blocked_us(&self) -> u64 {
        self.wall_us()
            .saturating_sub(self.cpu_us)
            .saturating_sub(self.runqueue_us)
    }
}

/// One draw of the render thread.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct DrawRecord {
    /// Wall time in each segment, by [`Segment::index`], in microseconds.
    pub(super) segments_us: [u64; SEGMENT_COUNT],
    /// The render thread's CPU time in each segment, in microseconds.
    pub(super) segments_cpu_us: [u64; SEGMENT_COUNT],
    /// How long the render thread waited for a CPU while runnable over the draw, in
    /// microseconds.
    pub(super) runqueue_us: u64,
    /// The probe's own wall time over the draw, which the segments leave out, in microseconds.
    pub(super) probe_us: u64,
    /// The GPU's spans, once the timer queries answered.
    pub(super) gpu_ns: Option<GpuDrawSpans>,
}

/// The GPU's time for one draw, in nanoseconds.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct GpuDrawSpans {
    /// The spans between the [`GPU_MARKS`].
    pub(super) stages: [u64; GPU_SPAN_COUNT],
    /// Each pass the draw ran, in order, from the mark before it.
    pub(super) passes: Vec<(GpuPass, u64)>,
}

impl DrawRecord {
    pub(super) fn wall_us(&self) -> u64 {
        self.segments_us.iter().sum()
    }

    pub(super) fn cpu_us(&self) -> u64 {
        self.segments_cpu_us.iter().sum()
    }

    /// The wall time the render thread neither ran nor waited for a CPU: it was blocked, on a
    /// lock, the driver, or the GPU.
    pub(super) fn blocked_us(&self) -> u64 {
        self.wall_us()
            .saturating_sub(self.cpu_us())
            .saturating_sub(self.runqueue_us)
    }

    fn part_us(&self, part: DrawPart) -> u64 {
        Segment::ALL
            .iter()
            .filter(|segment| segment.part() == part)
            .map(|segment| self.segments_us[segment.index()])
            .sum()
    }
}

/// The GPU's spans from the timestamps `marks` holds, in nanoseconds: those between the
/// [`GPU_MARKS`], and each pass's from the mark before it; `None` unless `marks` holds each of
/// the [`GPU_MARKS`] once, in order.
pub(super) fn gpu_spans(marks: &[(RenderStage, u64)]) -> Option<GpuDrawSpans> {
    let ends: Vec<(RenderStage, u64)> = marks
        .iter()
        .copied()
        .filter(|(stage, _)| GPU_MARKS.contains(stage))
        .collect();
    if !ends.iter().map(|(stage, _)| *stage).eq(GPU_MARKS) {
        return None;
    }
    let mut spans = GpuDrawSpans::default();
    for (span, pair) in spans.stages.iter_mut().zip(ends.windows(2)) {
        *span = pair[1].1.saturating_sub(pair[0].1);
    }
    spans.passes = marks
        .windows(2)
        .filter_map(|pair| {
            GpuPass::ending_at(pair[1].0).map(|pass| (pass, pair[1].1.saturating_sub(pair[0].1)))
        })
        .collect();
    Some(spans)
}

/// One turn of the window's frame clock.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct FrameCycle {
    pub(super) counter: i64,
    /// Wall time from `before-paint` to `after-paint`, in microseconds.
    pub(super) work_us: u64,
    /// The main thread's CPU time over the same span, in microseconds.
    pub(super) cpu_us: u64,
    /// How long the main thread waited for a CPU while runnable over the same span, in
    /// microseconds.
    pub(super) runqueue_us: u64,
}

/// When a cycle's frame reached the screen, from GDK's frame timings.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Presentation {
    pub(super) counter: i64,
    /// On `GLib`'s monotonic clock, in microseconds; `None` for a frame the compositor did not
    /// show.
    pub(super) presented_us: Option<u64>,
    /// The refresh interval GDK estimated, in microseconds; 0 when unknown.
    pub(super) refresh_us: u64,
}

/// Everything one run recorded.
#[derive(Debug, Default)]
pub(super) struct Recorded {
    pub(super) snapshots: Vec<SnapshotRecord>,
    pub(super) draws: Vec<DrawRecord>,
    pub(super) cycles: Vec<FrameCycle>,
    pub(super) presentations: Vec<Presentation>,
    /// The first frame drawn and the first taken showing each newer output of the program.
    pub(super) outputs_drawn: Vec<OutputDrawn>,
    pub(super) outputs_taken: Vec<OutputTaken>,
    /// How long the run measured, in microseconds.
    pub(super) wall_us: u64,
    /// The main thread's CPU time over the run, in microseconds.
    pub(super) main_cpu_us: u64,
}

/// A spread of values, in microseconds, by the nearest-rank method.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub(super) struct Spread {
    pub(super) mean: f64,
    pub(super) p50: u64,
    pub(super) p95: u64,
    pub(super) p99: u64,
    pub(super) max: u64,
}

impl Spread {
    pub(super) fn of(mut values: Vec<u64>) -> Self {
        values.sort_unstable();
        let Some(&max) = values.last() else {
            return Self::default();
        };
        #[expect(
            clippy::cast_precision_loss,
            reason = "sums of microseconds fit in f64"
        )]
        let mean = values.iter().sum::<u64>() as f64 / values.len() as f64;
        Self {
            mean,
            p50: percentile(&values, 50),
            p95: percentile(&values, 95),
            p99: percentile(&values, 99),
            max,
        }
    }

    /// The spread in percent of `interval_us`.
    fn share_of(self, interval_us: u64) -> Shares {
        #[expect(clippy::cast_precision_loss, reason = "microseconds fit in f64")]
        let share = |value: u64| value as f64 * 100.0 / interval_us.max(1) as f64;
        Shares {
            p50: share(self.p50),
            p95: share(self.p95),
            p99: share(self.p99),
            max: share(self.max),
        }
    }
}

/// A spread in percent of the refresh interval.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub(super) struct Shares {
    pub(super) p50: f64,
    pub(super) p95: f64,
    pub(super) p99: f64,
    pub(super) max: f64,
}

/// The value at `percent` of `sorted`, by the nearest-rank method.
fn percentile(sorted: &[u64], percent: usize) -> u64 {
    let rank = (sorted.len() * percent).div_ceil(100).max(1);
    sorted.get(rank - 1).copied().unwrap_or_default()
}

/// A draw's coarse parts.
#[derive(Debug, Default, PartialEq, Serialize)]
pub(super) struct PartSpreads {
    /// Rebuilding the cells: shaping and glyph rasterization.
    pub(super) cells: Spread,
    /// Submitting GL work: uploads, cell passes, custom shaders, glass, and the copy.
    pub(super) gl: Spread,
    /// Handing the frame's GPU work off, waiting for the GPU to finish it where the driver
    /// needs that, and exporting or reading it back.
    pub(super) gpu_wait: Spread,
    /// Binding the frame's texture, after the previous frame's GPU work where the frame handed
    /// off without waiting for it, and handing the frame to the main thread.
    pub(super) handoff: Spread,
    /// The render thread's work after drawing.
    pub(super) other: Spread,
}

impl PartSpreads {
    fn of(draws: &[DrawRecord]) -> Self {
        let part = |part| Spread::of(draws.iter().map(|draw| draw.part_us(part)).collect());
        Self {
            cells: part(DrawPart::Cells),
            gl: part(DrawPart::Gl),
            gpu_wait: part(DrawPart::GpuWait),
            handoff: part(DrawPart::Handoff),
            other: part(DrawPart::Other),
        }
    }
}

#[derive(Debug, PartialEq, Serialize)]
pub(super) struct SegmentSpread {
    pub(super) segment: Segment,
    /// The segment's wall time.
    #[serde(flatten)]
    pub(super) spread: Spread,
    /// The render thread's mean CPU time in the segment.
    pub(super) cpu_mean: f64,
}

impl SegmentSpread {
    fn of(draws: &[DrawRecord]) -> Vec<Self> {
        Segment::ALL
            .iter()
            .map(|&segment| {
                let index = segment.index();
                Self {
                    segment,
                    spread: Spread::of(draws.iter().map(|draw| draw.segments_us[index]).collect()),
                    cpu_mean: Spread::of(
                        draws
                            .iter()
                            .map(|draw| draw.segments_cpu_us[index])
                            .collect(),
                    )
                    .mean,
                }
            })
            .collect()
    }
}

#[derive(Debug, PartialEq, Serialize)]
pub(super) struct GpuSpans {
    /// Draws whose timer queries answered.
    pub(super) samples: usize,
    pub(super) total: Spread,
    pub(super) spans: Vec<GpuSpan>,
    /// Each pass within the spans, over the draws that ran it.
    pub(super) passes: Vec<GpuSpan>,
}

#[derive(Debug, PartialEq, Serialize)]
pub(super) struct GpuSpan {
    pub(super) name: String,
    /// Draws the span or pass is measured over.
    pub(super) samples: usize,
    #[serde(flatten)]
    pub(super) spread: Spread,
}

/// How far the terminal frames the snapshots showed trailed the window's geometry.
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub(super) struct GeometryTrail {
    /// Snapshots whose frame trailed the window's geometry, as when the snapshot skipped the wait
    /// or the frame did not come within it.
    pub(super) snapshots: usize,
    /// Those whose frame trailed by more than one snapshot.
    pub(super) beyond_one: usize,
    /// The most snapshots in a row a frame trailed the window's geometry by.
    pub(super) max: u32,
}

impl GeometryTrail {
    fn of(snapshots: &[SnapshotRecord]) -> Self {
        let trailing = |trail_min: u32| {
            snapshots
                .iter()
                .filter(|snapshot| snapshot.trail >= trail_min)
                .count()
        };
        Self {
            snapshots: trailing(1),
            beyond_one: trailing(2),
            max: snapshots
                .iter()
                .map(|snapshot| snapshot.trail)
                .max()
                .unwrap_or(0),
        }
    }
}

/// What a run's records show; times are in microseconds.
#[derive(Debug, PartialEq, Serialize)]
pub(super) struct Report {
    /// The refresh interval, the median of GDK's estimates.
    pub(super) refresh_us: u64,
    pub(super) wall_us: u64,
    /// The canvas's snapshots that took a new frame, which the main thread's time per frame
    /// covers.
    pub(super) frames_taken: usize,
    pub(super) frames_taken_per_second: f64,
    /// The main thread's wall time for the terminal per frame it took: taking the newest frame,
    /// waiting for one of the shown geometry, and building its texture.
    pub(super) main: Spread,
    /// That time in percent of the refresh interval.
    pub(super) main_share_percent: Shares,
    /// The main thread's CPU time per frame taken.
    pub(super) main_cpu: Spread,
    /// How long the main thread waited for a CPU while runnable, per frame taken.
    pub(super) main_runqueue: Spread,
    /// How long the main thread was blocked, as while waiting for a frame, per frame taken.
    pub(super) main_blocked: Spread,
    /// Taking the frame, the wait for one of the shown geometry included, per frame taken.
    pub(super) main_take: Spread,
    /// Building the frame's texture, per frame taken.
    pub(super) main_build: Spread,
    pub(super) geometry_trail: GeometryTrail,
    /// The render thread's draws.
    pub(super) draws: usize,
    pub(super) draws_per_second: f64,
    /// The render thread's wall time per draw.
    pub(super) draw: Spread,
    /// The draw's wall time in percent of the refresh interval.
    pub(super) draw_share_percent: Shares,
    /// The render thread's CPU time per draw.
    pub(super) draw_cpu: Spread,
    /// How long the render thread waited for a CPU while runnable, per draw.
    pub(super) draw_runqueue: Spread,
    /// How long the render thread was blocked, neither running nor waiting for a CPU, per draw.
    pub(super) draw_blocked: Spread,
    /// The probe's own wall time per draw, which the draw's wall time leaves out.
    pub(super) probe: Spread,
    pub(super) parts: PartSpreads,
    pub(super) segments: Vec<SegmentSpread>,
    /// The GPU's time per draw, from GL timestamps; `None` without timer queries.
    pub(super) gpu: Option<GpuSpans>,
    pub(super) cycles: usize,
    /// The main thread's wall time per frame clock cycle.
    pub(super) cycle_work: Spread,
    /// The same, for cycles that took a new terminal frame.
    pub(super) cycle_work_with_draw: Spread,
    pub(super) cycle_cpu: Spread,
    pub(super) cycle_runqueue: Spread,
    /// Cycles whose main-thread wall time exceeded the refresh interval.
    pub(super) cycles_over_refresh: usize,
    /// Those that would have fit it without the canvas's snapshot.
    pub(super) cycles_over_refresh_by_terminal: usize,
    pub(super) presented: usize,
    /// Cycles whose frame the compositor did not show.
    pub(super) unpresented: usize,
    /// Refreshes between presented frames that showed no new frame of the window.
    pub(super) missed_refreshes: u64,
    /// Those before a late frame whose cycle overran the refresh interval and would have fit
    /// without the canvas's snapshot; the busiest cycle counts when the compositor showed none
    /// of several.
    pub(super) missed_refreshes_by_terminal: u64,
    /// Those before a late frame whose cycle overran the refresh interval even without the
    /// canvas's snapshot.
    pub(super) missed_refreshes_by_frame_work: u64,
    /// Those before a late frame whose cycle fit the refresh interval, so work between cycles,
    /// the compositor, or the GPU held it back.
    pub(super) missed_refreshes_elsewhere: u64,
    /// Presented frames that came two or more refreshes after the previous one.
    pub(super) late_frames: usize,
    pub(super) window_fps: f64,
    /// Presented frames that took a new terminal frame, per second.
    pub(super) terminal_fps: f64,
    /// The main thread's CPU time in percent of the run's wall time.
    pub(super) main_thread_busy_percent: f64,
}

impl Report {
    pub(super) fn new(recorded: &Recorded, refresh_fallback_us: u64) -> Self {
        let refresh_us = median_refresh(&recorded.presentations).unwrap_or(refresh_fallback_us);
        let taken: Vec<&SnapshotRecord> = recorded
            .snapshots
            .iter()
            .filter(|snapshot| snapshot.took_frame)
            .collect();
        let drawn: HashSet<i64> = taken.iter().map(|snapshot| snapshot.frame).collect();
        let seconds = per_second(recorded.wall_us);
        let per_taken = |value: fn(&SnapshotRecord) -> u64| {
            Spread::of(taken.iter().map(|snapshot| value(snapshot)).collect())
        };
        let main = per_taken(SnapshotRecord::wall_us);
        let per_draw =
            |value: fn(&DrawRecord) -> u64| Spread::of(recorded.draws.iter().map(value).collect());
        let cycles =
            |value: fn(&FrameCycle) -> u64| Spread::of(recorded.cycles.iter().map(value).collect());
        let draw = per_draw(DrawRecord::wall_us);
        let presented: Vec<&Presentation> = recorded
            .presentations
            .iter()
            .filter(|presentation| presentation.presented_us.is_some())
            .collect();
        let terminal_presented = presented
            .iter()
            .filter(|presentation| drawn.contains(&presentation.counter))
            .count();
        let loads = CycleLoad::by_counter(recorded);
        let missed = MissedRefreshes::of(&recorded.presentations, refresh_us, &loads);
        let overruns: Vec<MissCause> = loads
            .values()
            .map(|load| load.cause(refresh_us))
            .filter(|cause| *cause != MissCause::Elsewhere)
            .collect();
        #[expect(clippy::cast_precision_loss, reason = "counts fit in f64")]
        let rate = |count: usize| count as f64 * seconds;
        #[expect(clippy::cast_precision_loss, reason = "microseconds fit in f64")]
        let main_thread_busy_percent =
            recorded.main_cpu_us as f64 * 100.0 / recorded.wall_us.max(1) as f64;
        Self {
            refresh_us,
            wall_us: recorded.wall_us,
            frames_taken: taken.len(),
            frames_taken_per_second: rate(taken.len()),
            main,
            main_share_percent: main.share_of(refresh_us),
            main_cpu: per_taken(|snapshot| snapshot.cpu_us),
            main_runqueue: per_taken(|snapshot| snapshot.runqueue_us),
            main_blocked: per_taken(SnapshotRecord::blocked_us),
            main_take: per_taken(|snapshot| snapshot.take_us),
            main_build: per_taken(|snapshot| snapshot.build_us),
            geometry_trail: GeometryTrail::of(&recorded.snapshots),
            draws: recorded.draws.len(),
            draws_per_second: rate(recorded.draws.len()),
            draw,
            draw_share_percent: draw.share_of(refresh_us),
            draw_cpu: per_draw(DrawRecord::cpu_us),
            draw_runqueue: per_draw(|draw| draw.runqueue_us),
            draw_blocked: per_draw(DrawRecord::blocked_us),
            probe: per_draw(|draw| draw.probe_us),
            parts: PartSpreads::of(&recorded.draws),
            segments: SegmentSpread::of(&recorded.draws),
            gpu: gpu_spreads(&recorded.draws),
            cycles: recorded.cycles.len(),
            cycle_work: cycles(|cycle| cycle.work_us),
            cycle_work_with_draw: Spread::of(
                recorded
                    .cycles
                    .iter()
                    .filter(|cycle| drawn.contains(&cycle.counter))
                    .map(|cycle| cycle.work_us)
                    .collect(),
            ),
            cycle_cpu: cycles(|cycle| cycle.cpu_us),
            cycle_runqueue: cycles(|cycle| cycle.runqueue_us),
            cycles_over_refresh: overruns.len(),
            cycles_over_refresh_by_terminal: overruns
                .iter()
                .filter(|cause| **cause == MissCause::Terminal)
                .count(),
            presented: presented.len(),
            unpresented: recorded.presentations.len() - presented.len(),
            missed_refreshes: missed.total,
            missed_refreshes_by_terminal: missed.terminal,
            missed_refreshes_by_frame_work: missed.frame_work,
            missed_refreshes_elsewhere: missed.elsewhere,
            late_frames: missed.late_frames,
            window_fps: rate(presented.len()),
            terminal_fps: rate(terminal_presented),
            main_thread_busy_percent,
        }
    }

    /// One line for the run's log.
    pub(super) fn summary(&self) -> String {
        let milliseconds = |microseconds: u64| format!("{:.2}", ms(microseconds));
        format!(
            "{} frames taken ({:.1}/s): main thread per frame p50 {} p95 {} p99 {} max {} ms, p99 \
             {:.0}% of the {} ms refresh (p99 take {} build {} blocked {} ms); {} draws \
             ({:.1}/s): render thread per draw p50 {} p99 {} max {} ms (cells {} gl {} gpu wait \
             {} handoff {} ms mean); cycles p99 {} ms, {} over the refresh, {} by the terminal; \
             {} missed refreshes, {} by the terminal, {} by other frame work, {} elsewhere; {} \
             snapshots trailed the window's geometry, {} by more than one, at most {}; window \
             {:.1} fps, terminal {:.1} fps; main thread busy {:.0}%",
            self.frames_taken,
            self.frames_taken_per_second,
            milliseconds(self.main.p50),
            milliseconds(self.main.p95),
            milliseconds(self.main.p99),
            milliseconds(self.main.max),
            self.main_share_percent.p99,
            milliseconds(self.refresh_us),
            milliseconds(self.main_take.p99),
            milliseconds(self.main_build.p99),
            milliseconds(self.main_blocked.p99),
            self.draws,
            self.draws_per_second,
            milliseconds(self.draw.p50),
            milliseconds(self.draw.p99),
            milliseconds(self.draw.max),
            format_mean(self.parts.cells.mean),
            format_mean(self.parts.gl.mean),
            format_mean(self.parts.gpu_wait.mean),
            format_mean(self.parts.handoff.mean),
            milliseconds(self.cycle_work.p99),
            self.cycles_over_refresh,
            self.cycles_over_refresh_by_terminal,
            self.missed_refreshes,
            self.missed_refreshes_by_terminal,
            self.missed_refreshes_by_frame_work,
            self.missed_refreshes_elsewhere,
            self.geometry_trail.snapshots,
            self.geometry_trail.beyond_one,
            self.geometry_trail.max,
            self.window_fps,
            self.terminal_fps,
            self.main_thread_busy_percent,
        )
    }
}

#[expect(clippy::cast_precision_loss, reason = "microseconds fit in f64")]
fn ms(microseconds: u64) -> f64 {
    microseconds as f64 / 1_000.0
}

fn format_mean(microseconds: f64) -> String {
    format!("{:.2}", microseconds / 1_000.0)
}

/// Events per second for one event over `wall_us`.
#[expect(clippy::cast_precision_loss, reason = "microseconds fit in f64")]
fn per_second(wall_us: u64) -> f64 {
    MICROSECONDS_PER_SECOND / wall_us.max(1) as f64
}

fn median_refresh(presentations: &[Presentation]) -> Option<u64> {
    let mut refreshes: Vec<u64> = presentations
        .iter()
        .map(|presentation| presentation.refresh_us)
        .filter(|refresh| *refresh > 0)
        .collect();
    refreshes.sort_unstable();
    refreshes.get(refreshes.len() / 2).copied()
}

fn gpu_spreads(draws: &[DrawRecord]) -> Option<GpuSpans> {
    let timed: Vec<&GpuDrawSpans> = draws
        .iter()
        .filter_map(|draw| draw.gpu_ns.as_ref())
        .collect();
    if timed.is_empty() {
        return None;
    }
    let micros = |nanoseconds: u64| nanoseconds / NANOSECONDS_PER_MICROSECOND;
    let spans = GPU_SPAN_NAMES
        .iter()
        .enumerate()
        .map(|(index, &name)| GpuSpan {
            name: name.to_owned(),
            samples: timed.len(),
            spread: Spread::of(
                timed
                    .iter()
                    .map(|spans| micros(spans.stages[index]))
                    .collect(),
            ),
        })
        .collect();
    let mut passes: BTreeMap<GpuPass, Vec<u64>> = BTreeMap::new();
    for (pass, nanoseconds) in timed.iter().flat_map(|spans| &spans.passes) {
        passes.entry(*pass).or_default().push(micros(*nanoseconds));
    }
    Some(GpuSpans {
        samples: timed.len(),
        total: Spread::of(
            timed
                .iter()
                .map(|spans| micros(spans.stages.iter().sum()))
                .collect(),
        ),
        spans,
        passes: passes
            .into_iter()
            .map(|(pass, times)| GpuSpan {
                name: pass.name(),
                samples: times.len(),
                spread: Spread::of(times),
            })
            .collect(),
    })
}

/// A cycle's main-thread wall time and the part of it the canvas's snapshots took, in
/// microseconds.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct CycleLoad {
    work_us: u64,
    draw_us: u64,
}

impl CycleLoad {
    /// Each recorded cycle's load by its counter.
    fn by_counter(recorded: &Recorded) -> HashMap<i64, Self> {
        let mut loads: HashMap<i64, Self> = recorded
            .cycles
            .iter()
            .map(|cycle| {
                let load = Self {
                    work_us: cycle.work_us,
                    draw_us: 0,
                };
                (cycle.counter, load)
            })
            .collect();
        for snapshot in &recorded.snapshots {
            loads.entry(snapshot.frame).or_default().draw_us += snapshot.wall_us();
        }
        loads
    }

    /// What held the cycle's frame back, were it late, against `refresh_us`.
    fn cause(self, refresh_us: u64) -> MissCause {
        if self.work_us <= refresh_us {
            MissCause::Elsewhere
        } else if self.work_us.saturating_sub(self.draw_us) <= refresh_us {
            MissCause::Terminal
        } else {
            MissCause::FrameWork
        }
    }
}

/// What held a late frame back.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum MissCause {
    /// Its cycle overran the refresh interval and would have fit without the canvas's snapshot.
    Terminal,
    /// Its cycle overran the refresh interval even without the canvas's snapshot.
    FrameWork,
    /// Its cycle fit the refresh interval: work between cycles, the compositor, or the GPU held
    /// it back.
    Elsewhere,
}

/// The refreshes that showed no new frame between presented frames, by what held the late frame
/// back.
#[derive(Debug, Default, PartialEq, Eq)]
struct MissedRefreshes {
    total: u64,
    terminal: u64,
    frame_work: u64,
    elsewhere: u64,
    late_frames: usize,
}

impl MissedRefreshes {
    /// Counts each gap between consecutive presented frames of `presentations` in whole
    /// refreshes of `refresh_us`; a gap of more than one missed the refreshes between, which
    /// count toward the cause of the busiest of `loads`' cycles after the earlier presented
    /// frame, up to the later one.
    fn of(
        presentations: &[Presentation],
        refresh_us: u64,
        loads: &HashMap<i64, CycleLoad>,
    ) -> Self {
        let mut presented: Vec<(i64, u64)> = presentations
            .iter()
            .filter_map(|presentation| Some((presentation.counter, presentation.presented_us?)))
            .collect();
        presented.sort_unstable();
        let mut missed = Self::default();
        let refresh_us = refresh_us.max(1);
        for pair in presented.windows(2) {
            let ((earlier, earlier_us), (later, later_us)) = (pair[0], pair[1]);
            let refreshes = (later_us.saturating_sub(earlier_us) + refresh_us / 2) / refresh_us;
            if refreshes < 2 {
                continue;
            }
            let skipped = refreshes - 1;
            missed.total += skipped;
            missed.late_frames += 1;
            let busiest = (earlier + 1..=later)
                .filter_map(|counter| loads.get(&counter))
                .max_by_key(|load| load.work_us);
            match busiest.map_or(MissCause::Elsewhere, |load| load.cause(refresh_us)) {
                MissCause::Terminal => missed.terminal += skipped,
                MissCause::FrameWork => missed.frame_work += skipped,
                MissCause::Elsewhere => missed.elsewhere += skipped,
            }
        }
        missed
    }
}

/// The cycles as tab-separated lines under a header, with whether each took a new terminal frame
/// and when it was presented.
pub(super) fn cycles_table(recorded: &Recorded) -> String {
    let drawn: HashSet<i64> = recorded
        .snapshots
        .iter()
        .filter(|snapshot| snapshot.took_frame)
        .map(|snapshot| snapshot.frame)
        .collect();
    let presentations: HashMap<i64, &Presentation> = recorded
        .presentations
        .iter()
        .map(|presentation| (presentation.counter, presentation))
        .collect();
    let mut table =
        String::from("counter\twork_us\tcpu_us\trunqueue_us\tdrew\tpresented_us\trefresh_us\n");
    for cycle in &recorded.cycles {
        let presentation = presentations.get(&cycle.counter);
        let presented = presentation
            .and_then(|presentation| presentation.presented_us)
            .map_or_else(String::new, |time| time.to_string());
        let refresh = presentation.map_or(0, |presentation| presentation.refresh_us);
        // Writing to a string cannot fail.
        let _ = writeln!(
            table,
            "{}\t{}\t{}\t{}\t{}\t{presented}\t{refresh}",
            cycle.counter,
            cycle.work_us,
            cycle.cpu_us,
            cycle.runqueue_us,
            u8::from(drawn.contains(&cycle.counter)),
        );
    }
    table
}

/// The snapshots as tab-separated lines under a header: their cycle, wall, take, build, CPU,
/// run-queue, and blocked time in microseconds, whether each took a new frame, and how many
/// snapshots its frame trailed the window's geometry by.
pub(super) fn snapshots_table(recorded: &Recorded) -> String {
    let mut table = String::from(
        "frame\twall_us\ttake_us\tbuild_us\tcpu_us\trunqueue_us\tblocked_us\ttook_frame\ttrail\n",
    );
    for snapshot in &recorded.snapshots {
        // Writing to a string cannot fail.
        let _ = writeln!(
            table,
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            snapshot.frame,
            snapshot.wall_us(),
            snapshot.take_us,
            snapshot.build_us,
            snapshot.cpu_us,
            snapshot.runqueue_us,
            snapshot.blocked_us(),
            u8::from(snapshot.took_frame),
            snapshot.trail,
        );
    }
    table
}

/// The render thread's draws as tab-separated lines under a header: their wall, CPU, run-queue,
/// blocked, and probe time, each segment's wall and CPU time, and the GPU's spans, all in
/// microseconds, then the GPU's passes as space-separated `name=microseconds` pairs.
pub(super) fn draws_table(recorded: &Recorded) -> String {
    let mut header = ["wall_us", "cpu_us", "runqueue_us", "blocked_us", "probe_us"]
        .map(str::to_owned)
        .to_vec();
    header.extend(
        Segment::ALL
            .iter()
            .map(|segment| format!("{}_us", segment.name())),
    );
    header.extend(
        Segment::ALL
            .iter()
            .map(|segment| format!("{}_cpu_us", segment.name())),
    );
    header.extend(GPU_SPAN_NAMES.iter().map(|name| format!("gpu_{name}_us")));
    header.push("gpu_passes_us".to_owned());
    let mut table = header.join("\t");
    table.push('\n');
    for draw in &recorded.draws {
        let mut row = vec![
            draw.wall_us().to_string(),
            draw.cpu_us().to_string(),
            draw.runqueue_us.to_string(),
            draw.blocked_us().to_string(),
            draw.probe_us.to_string(),
        ];
        row.extend(draw.segments_us.iter().map(ToString::to_string));
        row.extend(draw.segments_cpu_us.iter().map(ToString::to_string));
        row.extend((0..GPU_SPAN_COUNT).map(|index| {
            draw.gpu_ns.as_ref().map_or_else(String::new, |spans| {
                (spans.stages[index] / NANOSECONDS_PER_MICROSECOND).to_string()
            })
        }));
        row.push(draw.gpu_ns.as_ref().map_or_else(String::new, |spans| {
            spans
                .passes
                .iter()
                .map(|(pass, nanoseconds)| {
                    format!(
                        "{}={}",
                        pass.name(),
                        nanoseconds / NANOSECONDS_PER_MICROSECOND
                    )
                })
                .collect::<Vec<_>>()
                .join(" ")
        }));
        table.push_str(&row.join("\t"));
        table.push('\n');
    }
    table
}

#[cfg(test)]
mod tests {
    use super::*;

    const REFRESH_US: u64 = 16_667;

    fn presented(counter: i64, refreshes: u64) -> Presentation {
        Presentation {
            counter,
            presented_us: Some(1_000_000 + refreshes * REFRESH_US),
            refresh_us: REFRESH_US,
        }
    }

    fn snapshot(frame: i64, wall_us: u64, took_frame: bool) -> SnapshotRecord {
        let build_us = if took_frame { 100 } else { 0 };
        SnapshotRecord {
            frame,
            take_us: wall_us - build_us,
            build_us,
            cpu_us: wall_us / 2,
            runqueue_us: 0,
            took_frame,
            trail: u32::from(!took_frame),
        }
    }

    fn draw(segment_us: u64) -> DrawRecord {
        DrawRecord {
            segments_us: [segment_us; SEGMENT_COUNT],
            segments_cpu_us: [segment_us / 2; SEGMENT_COUNT],
            runqueue_us: segment_us,
            probe_us: 1,
            gpu_ns: None,
        }
    }

    #[test]
    fn percentiles_take_the_nearest_rank() {
        let values: Vec<u64> = (1..=200).collect();
        let spread = Spread::of(values);
        assert_eq!(
            (spread.p50, spread.p95, spread.p99, spread.max),
            (100, 190, 198, 200)
        );
        assert_eq!(Spread::of(vec![7]).p99, 7);
        assert_eq!(Spread::of(Vec::new()), Spread::default());
    }

    #[test]
    fn a_gap_of_whole_refreshes_counts_the_refreshes_it_skipped_toward_its_busiest_cycle() {
        // Frames 1 and 2 present a refresh apart, frame 3 is dropped, frame 4 lands three
        // refreshes after frame 2, frame 5 two after frame 4, and frame 6 two after frame 5.
        let presentations = [
            presented(1, 0),
            presented(2, 1),
            Presentation {
                counter: 3,
                presented_us: None,
                refresh_us: REFRESH_US,
            },
            presented(4, 4),
            presented(5, 6),
            presented(6, 8),
        ];
        let load = |work_us, draw_us| CycleLoad { work_us, draw_us };
        // Frame 3 fits without its draw, frame 5 does not, and frame 6 fits even with it.
        let loads = HashMap::from([
            (3, load(20_000, 10_000)),
            (4, load(5_000, 0)),
            (5, load(30_000, 1_000)),
            (6, load(9_000, 8_000)),
        ]);
        let missed = MissedRefreshes::of(&presentations, REFRESH_US, &loads);
        assert_eq!(
            missed,
            MissedRefreshes {
                total: 4,
                terminal: 2,
                frame_work: 1,
                elsewhere: 1,
                late_frames: 3,
            }
        );
    }

    #[test]
    fn a_frame_presented_a_little_off_its_refresh_misses_none() {
        let mut late = presented(2, 1);
        late.presented_us = late.presented_us.map(|time| time + REFRESH_US / 3);
        let presentations = [presented(1, 0), late, presented(3, 2)];
        let missed = MissedRefreshes::of(&presentations, REFRESH_US, &HashMap::new());
        assert_eq!(missed, MissedRefreshes::default());
    }

    #[test]
    fn every_segment_ends_at_one_stage_and_belongs_to_one_part() {
        let stages = [
            RenderStage::TargetBound,
            RenderStage::Prepared,
            RenderStage::CellsRebuilt,
            RenderStage::Drawn(DrawStage::AtlasesSynced),
            RenderStage::Drawn(DrawStage::CellsUploaded),
            RenderStage::Drawn(DrawStage::CellPassesDrawn),
            RenderStage::Drawn(DrawStage::CustomShadersDrawn),
            RenderStage::Drawn(DrawStage::GlassDrawn),
            RenderStage::Drawn(DrawStage::Copied),
            RenderStage::Drawn(DrawStage::Finished),
            RenderStage::Rendered,
            RenderStage::Finished,
            RenderStage::Published,
        ];
        let ended: Vec<Segment> = stages.into_iter().filter_map(Segment::ending_at).collect();
        assert_eq!(ended, Segment::ALL);
        assert_eq!(Segment::ending_at(RenderStage::Started), None);
        let passes = [
            DrawStage::CustomShaderDrawn { pass: 0 },
            DrawStage::GlassStepDrawn {
                slot: GlassSlot::Strip,
                step: GlassStep::Blurred,
            },
        ];
        let within: Vec<Option<Segment>> = passes
            .into_iter()
            .map(|stage| Segment::ending_at(RenderStage::Drawn(stage)))
            .collect();
        assert_eq!(within, [Some(Segment::CustomShaders), Some(Segment::Glass)]);
        let record = draw(10);
        let parts = [
            DrawPart::Cells,
            DrawPart::Gl,
            DrawPart::GpuWait,
            DrawPart::Handoff,
            DrawPart::Other,
        ];
        let summed: u64 = parts.into_iter().map(|part| record.part_us(part)).sum();
        assert_eq!(summed, record.wall_us());
        assert_eq!(record.part_us(DrawPart::Gl), 70);
    }

    #[test]
    fn gpu_spans_need_every_mark_in_order() {
        let marks: Vec<(RenderStage, u64)> =
            GPU_MARKS.into_iter().zip([0, 5, 15, 30, 50, 75]).collect();
        let spans = gpu_spans(&marks).unwrap();
        assert_eq!(spans.stages, [5, 10, 15, 20, 25]);
        assert_eq!(spans.passes, []);
        assert_eq!(gpu_spans(&marks[1..]), None);
    }

    #[test]
    fn each_gpu_pass_spans_from_the_mark_before_it_within_its_stage() {
        let shader = |pass| RenderStage::Drawn(DrawStage::CustomShaderDrawn { pass });
        let glass = |step| {
            RenderStage::Drawn(DrawStage::GlassStepDrawn {
                slot: GlassSlot::Pane { index: 1 },
                step,
            })
        };
        let marks = [
            (GPU_MARKS[0], 0),
            (GPU_MARKS[1], 5),
            (GPU_MARKS[2], 15),
            (shader(0), 20),
            (shader(1), 28),
            (GPU_MARKS[3], 30),
            (glass(GlassStep::Downscaled), 33),
            (glass(GlassStep::Blurred), 40),
            (glass(GlassStep::DrawnBack), 49),
            (GPU_MARKS[4], 50),
            (GPU_MARKS[5], 75),
        ];
        let spans = gpu_spans(&marks).unwrap();
        assert_eq!(spans.stages, [5, 10, 15, 20, 25]);
        let named: Vec<(String, u64)> = spans
            .passes
            .iter()
            .map(|(pass, nanoseconds)| (pass.name(), *nanoseconds))
            .collect();
        assert_eq!(
            named,
            [
                ("custom_shader_0".to_owned(), 5),
                ("custom_shader_1".to_owned(), 8),
                ("glass_pane_1_downscale".to_owned(), 3),
                ("glass_pane_1_blur".to_owned(), 7),
                ("glass_pane_1_draw_back".to_owned(), 9),
            ]
        );
        assert!(marks.iter().all(|(stage, _)| marks_gpu(*stage)));
    }

    #[test]
    fn the_report_rates_frames_over_the_run_and_shares_of_the_refresh() {
        let recorded = Recorded {
            snapshots: vec![
                snapshot(2, 500, true),
                snapshot(3, 13_000, true),
                snapshot(4, 300, false),
            ],
            draws: vec![draw(500), draw(1000)],
            cycles: (1..=4)
                .map(|counter| FrameCycle {
                    counter,
                    work_us: 20_000 * u64::from(counter == 3),
                    cpu_us: 1_000,
                    runqueue_us: 10,
                })
                .collect(),
            presentations: vec![
                presented(1, 0),
                presented(2, 1),
                presented(3, 3),
                presented(4, 4),
            ],
            wall_us: 2_000_000,
            main_cpu_us: 500_000,
            ..Recorded::default()
        };
        let report = Report::new(&recorded, 6_944);
        assert_eq!(report.refresh_us, REFRESH_US);
        assert_eq!(report.frames_taken, 2);
        assert_eq!(report.main.max, 13_000);
        assert!((report.main_share_percent.max - 78.0).abs() < 0.1);
        assert_eq!(report.main_build.max, 100);
        assert_eq!(report.draws, 2);
        assert_eq!(report.draw.max, 13_000);
        assert_eq!(
            (report.missed_refreshes, report.missed_refreshes_by_terminal),
            (1, 1)
        );
        assert_eq!(report.cycles_over_refresh_by_terminal, 1);
        assert_eq!(report.cycles_over_refresh, 1);
        assert!((report.window_fps - 2.0).abs() < f64::EPSILON);
        assert!((report.terminal_fps - 1.0).abs() < f64::EPSILON);
        assert!((report.main_thread_busy_percent - 25.0).abs() < f64::EPSILON);
        assert_eq!(
            report.geometry_trail,
            GeometryTrail {
                snapshots: 1,
                beyond_one: 0,
                max: 1,
            }
        );
        let draws = draws_table(&recorded);
        assert_eq!(draws.lines().count(), 3);
        assert!(
            draws.starts_with(
                "wall_us\tcpu_us\trunqueue_us\tblocked_us\tprobe_us\tbind_target_us\t"
            )
        );
        assert_eq!(
            snapshots_table(&recorded).lines().nth(3),
            Some("4\t300\t300\t0\t150\t0\t150\t0\t1")
        );
        assert_eq!(
            cycles_table(&recorded).lines().nth(3),
            Some("3\t20000\t1000\t10\t1\t1050001\t16667")
        );
        // Each draw of 13 segments of 1000 µs ran half of each and waited 1000 µs for a CPU.
        assert_eq!(report.draw_blocked.max, 13_000 - 6_500 - 1_000);
    }
}
