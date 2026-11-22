//! What [the frame budget scene](super) records while it measures: each snapshot in which the
//! terminal canvas takes a frame, timed on the main thread's monotonic clock and CPU clock; each
//! draw of the render thread, timed on its monotonic clock and CPU clock and, through GL timestamp
//! queries, on the GPU; and each cycle of the window's frame clock with GDK's timings of its
//! presentation.
//!
//! Each snapshot's and draw's wall time splits into its thread's CPU time, the time it waited for
//! a CPU while runnable, which the kernel's scheduler statistics give, and the rest, when it was
//! blocked: on a lock, a frame, the GL driver, or the GPU.
//!
//! The GPU runs a draw's commands after the render thread submitted them, so its spans say how
//! long the GPU worked on each part of the draw. The timestamps of consecutive marks also hold any
//! time the GPU spent on other contexts' work between them, so they bound the draw's own GPU time
//! from above.

use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use glow::HasContext as _;
use gtk4::{gdk, glib, prelude::*};
use mimux_gui::tab_terminal::OutputSequence;
use rustix::time::{ClockId, clock_gettime};
use serde::Serialize;

use super::{
    input_latency::{OutputDrawn, OutputTaken},
    keys::monotonic_us,
    report::{
        DrawRecord, FrameCycle, Presentation, Recorded, SEGMENT_COUNT, Segment, SnapshotRecord,
        gpu_spans, marks_gpu,
    },
};
use crate::frame_probe::{FrameProbe, RenderStage, SnapshotStage};

/// Bounds the draws and cycles a run keeps, about twenty minutes of frames at 144 Hz.
const RECORDS_MAX: usize = 200_000;
/// Draws whose GPU timings the recorder waits for at once; it gives up older ones.
const GPU_PENDING_MAX: usize = 64;

/// The GL implementation the render thread's context runs on.
#[derive(Clone, Debug, Serialize)]
pub(super) struct Driver {
    pub(super) renderer: String,
    pub(super) vendor: String,
    pub(super) version: String,
}

/// A snapshot in progress.
struct OpenSnapshot {
    frame: i64,
    started: Instant,
    started_cpu: Duration,
    started_runqueue: Option<u64>,
    taken: Option<(Instant, bool)>,
    /// How many snapshots the frame the canvas shows trails the window's geometry by.
    trail: u32,
    /// The output the new frame shows and when it was taken, on `GLib`'s monotonic clock.
    output: Option<(OutputSequence, u64)>,
}

/// A draw in progress.
struct OpenDraw {
    /// When the last stage ended, on the monotonic clock and on the render thread's CPU clock.
    last: Instant,
    last_cpu: Duration,
    started_runqueue: Option<u64>,
    segments_us: [u64; SEGMENT_COUNT],
    segments_cpu_us: [u64; SEGMENT_COUNT],
    probe_us: u64,
    gpu: Vec<(RenderStage, glow::Query)>,
}

/// A frame clock cycle in progress.
#[derive(Clone, Copy)]
struct OpenCycle {
    counter: i64,
    started: Instant,
    started_cpu: Duration,
    started_runqueue: Option<u64>,
}

/// The records of one run, which the canvas's probe and the frame clock's handlers write.
pub(super) struct Recorder {
    measuring: bool,
    started: Instant,
    /// The main thread's CPU clock when the recording started, which [`Recorder::start`] runs on.
    started_cpu: Duration,
    ended: Option<(Instant, Duration)>,
    /// The frame clock's counter of the cycle in progress, which snapshots belong to.
    frame: i64,
    cycle: Option<OpenCycle>,
    snapshot: Option<OpenSnapshot>,
    snapshots: Vec<SnapshotRecord>,
    draw: Option<OpenDraw>,
    draws: Vec<DrawRecord>,
    cycles: Vec<FrameCycle>,
    presentations: Vec<Presentation>,
    /// The first frame drawn and the first taken showing each newer output.
    outputs_drawn: Vec<OutputDrawn>,
    outputs_taken: Vec<OutputTaken>,
    /// The next cycle whose timings to read.
    next_timings: Option<i64>,
    /// Cycles whose timings GDK dropped from its history before they completed.
    timings_lost: usize,
    gpu: Option<GpuTimer>,
    driver: Option<Driver>,
    dropped: usize,
}

impl Recorder {
    /// Starts recording now, timing draws on the GPU too unless `cpu_only`.
    pub(super) fn start(cpu_only: bool) -> Self {
        Self {
            measuring: true,
            started: Instant::now(),
            started_cpu: thread_cpu(),
            ended: None,
            frame: 0,
            cycle: None,
            snapshot: None,
            snapshots: Vec::new(),
            draw: None,
            draws: Vec::new(),
            cycles: Vec::new(),
            presentations: Vec::new(),
            outputs_drawn: Vec::new(),
            outputs_taken: Vec::new(),
            next_timings: None,
            timings_lost: 0,
            gpu: (!cpu_only).then(GpuTimer::default),
            driver: None,
            dropped: 0,
        }
    }

    /// Stops recording snapshots, draws, and cycles; timings of recorded cycles and GPU timings of
    /// recorded draws still arrive. Runs on the main thread.
    pub(super) fn stop(&mut self) {
        if self.measuring {
            self.measuring = false;
            self.ended = Some((Instant::now(), thread_cpu()));
        }
    }

    pub(super) fn driver(&self) -> Option<Driver> {
        self.driver.clone()
    }

    /// Records the snapshots, draws, and cycles dropped beyond [`RECORDS_MAX`] and the timings
    /// GDK lost.
    pub(super) const fn losses(&self) -> (usize, usize) {
        (self.dropped, self.timings_lost)
    }

    /// Hands over what the run recorded.
    pub(super) fn take(&mut self) -> Recorded {
        let (ended, ended_cpu) = self.ended.unwrap_or_else(|| (Instant::now(), thread_cpu()));
        Recorded {
            snapshots: std::mem::take(&mut self.snapshots),
            draws: std::mem::take(&mut self.draws),
            cycles: std::mem::take(&mut self.cycles),
            presentations: std::mem::take(&mut self.presentations),
            outputs_drawn: std::mem::take(&mut self.outputs_drawn),
            outputs_taken: std::mem::take(&mut self.outputs_taken),
            wall_us: micros(ended.saturating_duration_since(self.started)),
            main_cpu_us: micros(ended_cpu.saturating_sub(self.started_cpu)),
        }
    }

    fn snapshot_stage_ended(&mut self, stage: SnapshotStage) {
        let now = Instant::now();
        match stage {
            SnapshotStage::Started => {
                self.snapshot = self.measuring.then(|| OpenSnapshot {
                    frame: self.frame,
                    started_runqueue: runqueue_ns(),
                    started: Instant::now(),
                    started_cpu: thread_cpu(),
                    taken: None,
                    trail: 0,
                    output: None,
                });
            }
            SnapshotStage::Taken {
                trail,
                output_sequence,
                ..
            } => {
                if let Some(snapshot) = self.snapshot.as_mut() {
                    snapshot.taken = Some((now, false));
                    snapshot.trail = trail;
                    snapshot.output = output_sequence.map(|sequence| (sequence, monotonic_us()));
                }
            }
            SnapshotStage::Built | SnapshotStage::Kept => {
                if let Some(snapshot) = self.snapshot.as_mut() {
                    let took_frame = stage == SnapshotStage::Built;
                    snapshot.taken = snapshot.taken.map(|(taken, _)| (taken, took_frame));
                }
                self.finish_snapshot(now);
            }
        }
    }

    /// Records the snapshot in progress, which ends at `now`.
    fn finish_snapshot(&mut self, now: Instant) {
        let Some(snapshot) = self.snapshot.take() else {
            return;
        };
        let Some((taken, took_frame)) = snapshot.taken else {
            return;
        };
        if took_frame
            && let Some((output_sequence, taken_us)) = snapshot.output
            && self
                .outputs_taken
                .last()
                .is_none_or(|last| output_sequence > last.output_sequence)
            && self.outputs_taken.len() < RECORDS_MAX
        {
            self.outputs_taken.push(OutputTaken {
                output_sequence,
                taken_us,
                frame: snapshot.frame,
            });
        }
        if self.snapshots.len() >= RECORDS_MAX {
            self.dropped += 1;
            return;
        }
        self.snapshots.push(SnapshotRecord {
            frame: snapshot.frame,
            take_us: micros(taken.saturating_duration_since(snapshot.started)),
            build_us: micros(now.saturating_duration_since(taken)),
            cpu_us: micros(thread_cpu().saturating_sub(snapshot.started_cpu)),
            runqueue_us: runqueue_us_since(snapshot.started_runqueue),
            took_frame,
            trail: snapshot.trail,
        });
    }

    fn render_stage_ended(&mut self, gl: &glow::Context, stage: RenderStage) {
        let now = Instant::now();
        let now_cpu = thread_cpu();
        if stage == RenderStage::Started {
            self.abandon_draw();
            if self.measuring {
                let started_runqueue = runqueue_ns();
                self.draw = Some(OpenDraw {
                    last: Instant::now(),
                    last_cpu: thread_cpu(),
                    started_runqueue,
                    segments_us: [0; SEGMENT_COUNT],
                    segments_cpu_us: [0; SEGMENT_COUNT],
                    probe_us: 0,
                    gpu: Vec::new(),
                });
            }
            return;
        }
        if stage == RenderStage::TargetBound {
            self.read_driver(gl);
            if let Some(gpu) = self.gpu.as_mut() {
                gpu.collect(gl, &mut self.draws);
            }
        }
        let Some(draw) = self.draw.as_mut() else {
            return;
        };
        if let Some(segment) = Segment::ending_at(stage) {
            draw.segments_us[segment.index()] += micros(now.saturating_duration_since(draw.last));
            draw.segments_cpu_us[segment.index()] += micros(now_cpu.saturating_sub(draw.last_cpu));
        }
        if let Some(gpu) = self.gpu.as_mut()
            && marks_gpu(stage)
            && let Some(query) = gpu.mark(gl)
        {
            draw.gpu.push((stage, query));
        }
        // The probe's own work counts toward no segment.
        draw.last = Instant::now();
        draw.last_cpu = thread_cpu();
        draw.probe_us += micros(draw.last.saturating_duration_since(now));
        if stage == RenderStage::Published {
            self.finish_draw();
        }
    }

    /// Records when the render thread published the first frame showing `output_sequence`.
    fn output_drawn(&mut self, output_sequence: OutputSequence) {
        if self.measuring
            && self
                .outputs_drawn
                .last()
                .is_none_or(|last| output_sequence > last.output_sequence)
            && self.outputs_drawn.len() < RECORDS_MAX
        {
            self.outputs_drawn.push(OutputDrawn {
                output_sequence,
                drawn_us: monotonic_us(),
            });
        }
    }

    fn finish_draw(&mut self) {
        let Some(draw) = self.draw.take() else {
            return;
        };
        let runqueue_us = runqueue_us_since(draw.started_runqueue);
        if self.draws.len() >= RECORDS_MAX {
            self.dropped += 1;
            if let Some(gpu) = self.gpu.as_mut() {
                gpu.recycle(draw.gpu);
            }
            return;
        }
        let index = self.draws.len();
        self.draws.push(DrawRecord {
            segments_us: draw.segments_us,
            segments_cpu_us: draw.segments_cpu_us,
            runqueue_us,
            probe_us: draw.probe_us,
            gpu_ns: None,
        });
        if let Some(gpu) = self.gpu.as_mut() {
            gpu.wait_for(index, draw.gpu);
        }
    }

    /// Forgets a draw that never published its frame.
    fn abandon_draw(&mut self) {
        if let (Some(draw), Some(gpu)) = (self.draw.take(), self.gpu.as_mut()) {
            gpu.recycle(draw.gpu);
        }
    }

    fn read_driver(&mut self, gl: &glow::Context) {
        if self.driver.is_none() {
            // SAFETY: the render thread's context is current while it draws.
            self.driver = Some(unsafe {
                Driver {
                    renderer: gl.get_parameter_string(glow::RENDERER),
                    vendor: gl.get_parameter_string(glow::VENDOR),
                    version: gl.get_parameter_string(glow::VERSION),
                }
            });
        }
    }

    fn cycle_started(&mut self, counter: i64) {
        self.frame = counter;
        self.snapshot = None;
        self.cycle = self.measuring.then(|| OpenCycle {
            counter,
            started_runqueue: runqueue_ns(),
            started: Instant::now(),
            started_cpu: thread_cpu(),
        });
    }

    fn cycle_ended(&mut self, clock: &gdk::FrameClock) {
        if let Some(cycle) = self.cycle.take()
            && cycle.counter == clock.frame_counter()
        {
            if self.cycles.len() < RECORDS_MAX {
                self.cycles.push(FrameCycle {
                    counter: cycle.counter,
                    work_us: micros(cycle.started.elapsed()),
                    cpu_us: micros(thread_cpu().saturating_sub(cycle.started_cpu)),
                    runqueue_us: runqueue_us_since(cycle.started_runqueue),
                });
            } else {
                self.dropped += 1;
            }
        }
        self.read_timings(clock);
    }

    /// Reads the timings of every recorded cycle the clock has completed since the last read.
    fn read_timings(&mut self, clock: &gdk::FrameClock) {
        let (Some(first), Some(last)) = (self.cycles.first(), self.cycles.last()) else {
            return;
        };
        let (first, last) = (first.counter, last.counter);
        let mut counter = self.next_timings.unwrap_or(first);
        if counter < clock.history_start() {
            self.timings_lost += usize::try_from(clock.history_start() - counter).unwrap_or(0);
            counter = clock.history_start();
        }
        while counter <= last.min(clock.frame_counter()) {
            let Some(timings) = clock
                .timings(counter)
                .filter(gdk::FrameTimings::is_complete)
            else {
                break;
            };
            self.presentations.push(Presentation {
                counter,
                presented_us: u64::try_from(timings.presentation_time())
                    .ok()
                    .filter(|time| *time > 0),
                refresh_us: u64::try_from(timings.refresh_interval()).unwrap_or(0),
            });
            counter += 1;
        }
        self.next_timings = Some(counter);
    }
}

/// A recorder both threads write into.
pub(super) type SharedRecorder = Arc<Mutex<Recorder>>;

/// Locks `recorder`; a thread that panicked holding it leaves its records as they stood.
pub(super) fn lock(recorder: &SharedRecorder) -> MutexGuard<'_, Recorder> {
    recorder.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The probe the scene installs on the terminal canvas, which records into its recorder.
pub(super) struct StageProbe(pub(super) SharedRecorder);

impl FrameProbe for StageProbe {
    fn render_stage_ended(&self, gl: &glow::Context, stage: RenderStage) {
        lock(&self.0).render_stage_ended(gl, stage);
    }

    fn snapshot_stage_ended(&self, stage: SnapshotStage) {
        lock(&self.0).snapshot_stage_ended(stage);
    }

    fn output_drawn(&self, output_sequence: OutputSequence) {
        lock(&self.0).output_drawn(output_sequence);
    }
}

/// The recorder's handlers on a window's frame clock.
pub(super) struct ClockWatch {
    clock: gdk::FrameClock,
    handlers: [glib::SignalHandlerId; 2],
}

impl ClockWatch {
    /// Records each of `clock`'s cycles into `recorder`.
    pub(super) fn new(clock: &gdk::FrameClock, recorder: &SharedRecorder) -> Self {
        let started = Arc::clone(recorder);
        let before = clock.connect_before_paint(move |clock| {
            lock(&started).cycle_started(clock.frame_counter());
        });
        let ended = Arc::clone(recorder);
        let after = clock.connect_after_paint(move |clock| {
            lock(&ended).cycle_ended(clock);
        });
        Self {
            clock: clock.clone(),
            handlers: [before, after],
        }
    }

    pub(super) fn stop(self) {
        for handler in self.handlers {
            self.clock.disconnect(handler);
        }
    }
}

/// GL timestamp queries, reused once read.
#[derive(Default)]
struct GpuTimer {
    free: Vec<glow::Query>,
    pending: VecDeque<PendingDraw>,
}

/// A recorded draw whose timestamps the GPU has not all written yet.
struct PendingDraw {
    draw: usize,
    marks: Vec<(RenderStage, glow::Query)>,
}

impl GpuTimer {
    /// Has the GPU write its time once it finished the commands before this one; `None` when
    /// the driver has no query to spare.
    fn mark(&mut self, gl: &glow::Context) -> Option<glow::Query> {
        // SAFETY: the render thread's context is current while it draws, and the queries belong
        // to it.
        unsafe {
            let query = match self.free.pop() {
                Some(query) => query,
                None => gl.create_query().ok()?,
            };
            gl.query_counter(query, glow::TIMESTAMP);
            Some(query)
        }
    }

    fn wait_for(&mut self, draw: usize, marks: Vec<(RenderStage, glow::Query)>) {
        if self.pending.len() >= GPU_PENDING_MAX
            && let Some(oldest) = self.pending.pop_front()
        {
            self.recycle(oldest.marks);
        }
        self.pending.push_back(PendingDraw { draw, marks });
    }

    fn recycle(&mut self, marks: Vec<(RenderStage, glow::Query)>) {
        self.free.extend(marks.into_iter().map(|(_, query)| query));
    }

    /// Reads the timestamps of the pending draws the GPU finished, oldest first, into `draws`.
    fn collect(&mut self, gl: &glow::Context, draws: &mut [DrawRecord]) {
        while let Some(pending) = self.pending.front() {
            // SAFETY: the render thread's context is current, and the queries belong to it.
            let answered = pending.marks.iter().all(|(_, query)| unsafe {
                gl.get_query_parameter_u32(*query, glow::QUERY_RESULT_AVAILABLE) != 0
            });
            if !answered {
                break;
            }
            let Some(pending) = self.pending.pop_front() else {
                break;
            };
            let times: Vec<(RenderStage, u64)> = pending
                .marks
                .iter()
                // SAFETY: as above; the result is available.
                .map(|(stage, query)| {
                    (*stage, unsafe {
                        gl.get_query_parameter_u64(*query, glow::QUERY_RESULT)
                    })
                })
                .collect();
            if let Some(draw) = draws.get_mut(pending.draw) {
                draw.gpu_ns = gpu_spans(&times);
            }
            self.recycle(pending.marks);
        }
    }
}

/// How long the calling thread has waited for a CPU while runnable, in nanoseconds, from the
/// scheduler's statistics; `None` where the kernel keeps none.
fn runqueue_ns() -> Option<u64> {
    let statistics = std::fs::read_to_string("/proc/thread-self/schedstat").ok()?;
    statistics.split_whitespace().nth(1)?.parse().ok()
}

/// How long the calling thread has waited for a CPU since it had waited `started` nanoseconds,
/// in microseconds; 0 where the kernel keeps no statistics.
fn runqueue_us_since(started: Option<u64>) -> u64 {
    started
        .zip(runqueue_ns())
        .map_or(0, |(started, now)| now.saturating_sub(started) / 1_000)
}

/// The calling thread's CPU time so far.
fn thread_cpu() -> Duration {
    let time = clock_gettime(ClockId::ThreadCPUTime);
    Duration::new(
        u64::try_from(time.tv_sec).unwrap_or(0),
        u32::try_from(time.tv_nsec).unwrap_or(0),
    )
}

fn micros(duration: Duration) -> u64 {
    u64::try_from(duration.as_micros()).unwrap_or(u64::MAX)
}
