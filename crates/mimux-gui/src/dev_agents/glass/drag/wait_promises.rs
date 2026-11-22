//! What the drag checks of [the geometry wait](crate::render_thread): a [frame probe](WaitProbe)
//! records how each snapshot's wait for a frame of its geometry went and when the first frame of
//! each new geometry arrived, and [`judge`] finds the promises the wait broke, in any load:
//!
//! - a snapshot showed a frame trailing its geometry although that geometry's frame had arrived
//!   before its wait ended;
//! - a snapshot that waited showed a frame trailing its geometry by more than one snapshot;
//! - the wait stopped without the late frames in a row that stop it;
//! - a snapshot skipped the wait after the scene stood still long enough for it to return.
//!
//! Trails the wait allows, after a wait that timed out or while it skips waiting, are counted with
//! how late their geometry's frame came, beside the load the render thread ran under.

use std::{
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};

use crate::{
    frame_probe::{FrameProbe, RenderStage, SnapshotStage},
    render_thread::{
        GeometryArrival, GeometryGeneration, GeometryWaitOutcome, LATE_IN_A_ROW_TO_SKIP,
    },
};

/// Bounds each list of records; a drag draws a few hundred frames.
const RECORDS_MAX: usize = 100_000;

/// How a snapshot's wait for a frame of its geometry went.
#[derive(Clone, Copy, Debug)]
pub(super) struct SnapshotRecord {
    trail: u32,
    wanted: GeometryGeneration,
    wait: GeometryWaitOutcome,
}

/// The first frame of a new geometry arriving.
#[derive(Clone, Copy, Debug)]
pub(super) struct ArrivalRecord {
    /// When the probe heard of it, after the frame was in the slot.
    at: Instant,
    arrival: GeometryArrival,
    /// How long the render thread had waited for a CPU while runnable so far; `None` where the
    /// kernel keeps no statistics.
    render_runqueue: Option<Duration>,
}

#[derive(Default)]
struct Records {
    snapshots: Vec<SnapshotRecord>,
    arrivals: Vec<ArrivalRecord>,
}

/// Records each snapshot's wait and each new geometry's first frame.
#[derive(Default)]
pub(super) struct WaitProbe {
    records: Mutex<Records>,
}

impl WaitProbe {
    /// How many snapshots it recorded so far.
    pub(super) fn snapshot_count(&self) -> usize {
        self.lock().snapshots.len()
    }

    /// The snapshots and arrivals recorded so far.
    pub(super) fn records(&self) -> (Vec<SnapshotRecord>, Vec<ArrivalRecord>) {
        let records = self.lock();
        (records.snapshots.clone(), records.arrivals.clone())
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Records> {
        self.records.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl FrameProbe for WaitProbe {
    fn render_stage_ended(&self, _gl: &glow::Context, _stage: RenderStage) {}

    fn snapshot_stage_ended(&self, stage: SnapshotStage) {
        if let SnapshotStage::Taken {
            trail,
            wanted,
            wait,
            ..
        } = stage
        {
            let mut records = self.lock();
            if records.snapshots.len() < RECORDS_MAX {
                records.snapshots.push(SnapshotRecord {
                    trail,
                    wanted,
                    wait,
                });
            }
        }
    }

    fn geometry_frame_arrived(&self, arrival: GeometryArrival) {
        let record = ArrivalRecord {
            at: Instant::now(),
            arrival,
            render_runqueue: runqueue(),
        };
        let mut records = self.lock();
        if records.arrivals.len() < RECORDS_MAX {
            records.arrivals.push(record);
        }
    }
}

/// How long the calling thread has waited for a CPU while runnable, from the scheduler's
/// statistics; `None` where the kernel keeps none.
fn runqueue() -> Option<Duration> {
    let statistics = std::fs::read_to_string("/proc/thread-self/schedstat").ok()?;
    let nanoseconds = statistics.split_whitespace().nth(1)?.parse().ok()?;
    Some(Duration::from_nanos(nanoseconds))
}

/// A promise of the geometry wait that the recorded snapshots and arrivals show broken.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum BrokenPromise {
    /// Snapshot `snapshot` trailed by `trail` although its geometry's frame arrived before its
    /// wait ended.
    TrailedAfterItsFrame { snapshot: usize, trail: u32 },
    /// Snapshot `snapshot` trailed by `trail` while the render thread said it drew nothing.
    TrailedWhileNotDrawing { snapshot: usize, trail: u32 },
    /// Snapshot `snapshot` waited and still trailed by `trail`, more than one snapshot.
    TrailedBeyondOneWhileWaiting { snapshot: usize, trail: u32 },
    /// Arrival `arrival` stopped the wait without the late frames in a row that stop it.
    StoppedWithoutLateFrames { arrival: usize },
    /// Snapshot `snapshot` skipped the wait once the scene had stood still for it to return.
    DidNotReturn { snapshot: usize },
    /// No snapshot after the scene stood still asked for a new geometry, so whether the wait
    /// returned is unknown.
    ReturnUnchecked,
}

/// Trails the wait allows, of one kind: how many, and how late their geometries' frames came
/// after the main thread changed the geometry.
#[derive(Debug, Default, PartialEq)]
pub(super) struct AllowedTrails {
    count: usize,
    /// Sorted; trails whose geometry's frame never came are left out.
    latencies: Vec<Duration>,
}

impl AllowedTrails {
    fn add(&mut self, latency: Option<Duration>) {
        self.count += 1;
        if let Some(latency) = latency {
            let at = self.latencies.partition_point(|known| *known <= latency);
            self.latencies.insert(at, latency);
        }
    }

    fn describe(&self) -> String {
        let milliseconds = |latency: &Duration| latency.as_secs_f64() * 1_000.0;
        match (
            self.latencies.get(self.latencies.len() / 2),
            self.latencies.last(),
        ) {
            (Some(median), Some(max)) => format!(
                "{} (their frames came {:.1} ms median, {:.1} ms max after the change)",
                self.count,
                milliseconds(median),
                milliseconds(max)
            ),
            _ => self.count.to_string(),
        }
    }
}

/// What the recorded snapshots and arrivals show of the geometry wait.
#[derive(Debug, Default, PartialEq)]
pub(super) struct WaitJudgment {
    pub(super) broken: Vec<BrokenPromise>,
    /// Snapshots by how their wait went: in time, timed out, skipped.
    in_time: usize,
    timed_out: usize,
    skipped: usize,
    after_timeouts: AllowedTrails,
    while_skipping: AllowedTrails,
    stops: usize,
    /// How long the render thread waited for a CPU while runnable, from the first new geometry's
    /// frame to the last.
    render_runqueue: Option<Duration>,
}

impl WaitJudgment {
    /// One line on how the wait went, with `load`, the system's load averages around the check.
    pub(super) fn describe(&self, load: &str) -> String {
        let runqueue = self.render_runqueue.map_or_else(String::new, |waited| {
            format!(
                "; the render thread waited {:.1} ms for a CPU",
                waited.as_secs_f64() * 1_000.0
            )
        });
        format!(
            "geometry wait: {} snapshots took a new geometry's frame in time, {} timed out, {} \
             skipped waiting; trails it allows: after timeouts {}, while skipping {}; it stopped \
             {} times{runqueue}; load average {load}",
            self.in_time,
            self.timed_out,
            self.skipped,
            self.after_timeouts.describe(),
            self.while_skipping.describe(),
            self.stops,
        )
    }
}

/// Judges the geometry wait from `snapshots` and `arrivals`, in the order they were recorded;
/// the snapshots from `stood_still_at` on came after the scene stood still for the wait to return.
pub(super) fn judge(
    snapshots: &[SnapshotRecord],
    arrivals: &[ArrivalRecord],
    stood_still_at: usize,
) -> WaitJudgment {
    let mut judgment = WaitJudgment::default();
    let arrival_of = |wanted: GeometryGeneration| {
        arrivals
            .iter()
            .find(|record| record.arrival.generation >= wanted)
    };
    for (index, snapshot) in snapshots.iter().enumerate() {
        let trailed = snapshot.trail > 0;
        let arrival = arrival_of(snapshot.wanted);
        match snapshot.wait {
            GeometryWaitOutcome::InTime => judgment.in_time += 1,
            GeometryWaitOutcome::TimedOut { .. } => judgment.timed_out += 1,
            GeometryWaitOutcome::Skipped => judgment.skipped += 1,
            GeometryWaitOutcome::Unchanged | GeometryWaitOutcome::NotDrawing => {}
        }
        let broken = match snapshot.wait {
            GeometryWaitOutcome::Unchanged | GeometryWaitOutcome::InTime if trailed => {
                Some(BrokenPromise::TrailedAfterItsFrame {
                    snapshot: index,
                    trail: snapshot.trail,
                })
            }
            GeometryWaitOutcome::TimedOut { deadline }
                if trailed && arrival.is_some_and(|arrival| arrival.at < deadline) =>
            {
                Some(BrokenPromise::TrailedAfterItsFrame {
                    snapshot: index,
                    trail: snapshot.trail,
                })
            }
            GeometryWaitOutcome::NotDrawing if trailed => {
                Some(BrokenPromise::TrailedWhileNotDrawing {
                    snapshot: index,
                    trail: snapshot.trail,
                })
            }
            _ => None,
        };
        let waited = matches!(
            snapshot.wait,
            GeometryWaitOutcome::InTime | GeometryWaitOutcome::TimedOut { .. }
        );
        let broken = broken.or((waited && snapshot.trail > 1).then_some(
            BrokenPromise::TrailedBeyondOneWhileWaiting {
                snapshot: index,
                trail: snapshot.trail,
            },
        ));
        if let Some(broken) = broken {
            judgment.broken.push(broken);
        } else if trailed {
            let latency = arrival.map(|arrival| arrival.arrival.latency);
            match snapshot.wait {
                GeometryWaitOutcome::TimedOut { .. } => judgment.after_timeouts.add(latency),
                GeometryWaitOutcome::Skipped => judgment.while_skipping.add(latency),
                _ => {}
            }
        }
        if index >= stood_still_at && snapshot.wait == GeometryWaitOutcome::Skipped {
            judgment
                .broken
                .push(BrokenPromise::DidNotReturn { snapshot: index });
        }
    }
    let still = snapshots.get(stood_still_at..).unwrap_or_default();
    if !still
        .iter()
        .any(|snapshot| snapshot.wait != GeometryWaitOutcome::Unchanged)
    {
        judgment.broken.push(BrokenPromise::ReturnUnchecked);
    }
    let late_in_a_row = usize::from(LATE_IN_A_ROW_TO_SKIP);
    for (index, record) in arrivals.iter().enumerate() {
        if !record.arrival.stopped_the_wait {
            continue;
        }
        judgment.stops += 1;
        let late = index + 1 >= late_in_a_row
            && arrivals[index + 1 - late_in_a_row..=index]
                .iter()
                .all(|record| record.arrival.latency > record.arrival.budget);
        if !late {
            judgment
                .broken
                .push(BrokenPromise::StoppedWithoutLateFrames { arrival: index });
        }
    }
    judgment.render_runqueue = arrivals
        .first()
        .and_then(|first| first.render_runqueue)
        .zip(arrivals.last().and_then(|last| last.render_runqueue))
        .map(|(first, last)| last.saturating_sub(first));
    judgment
}

#[cfg(test)]
mod tests {
    use super::*;

    const BUDGET: Duration = Duration::from_millis(10);
    const PROMPT: Duration = Duration::from_millis(4);
    const LATE: Duration = Duration::from_millis(30);

    fn generation(number: u64) -> GeometryGeneration {
        (0..number).fold(GeometryGeneration::default(), |generation, _| {
            generation.next()
        })
    }

    fn snapshot(wanted: u64, wait: GeometryWaitOutcome, trail: u32) -> SnapshotRecord {
        SnapshotRecord {
            trail,
            wanted: generation(wanted),
            wait,
        }
    }

    fn arrival(at: Instant, number: u64, latency: Duration, stopped: bool) -> ArrivalRecord {
        ArrivalRecord {
            at,
            arrival: GeometryArrival {
                generation: generation(number),
                latency,
                budget: BUDGET,
                stopped_the_wait: stopped,
            },
            render_runqueue: None,
        }
    }

    /// A snapshot after the scene stood still that waited for its frame in time.
    fn returned(wanted: u64) -> SnapshotRecord {
        snapshot(wanted, GeometryWaitOutcome::InTime, 0)
    }

    #[test]
    fn trails_after_timeouts_and_while_skipping_are_allowed_and_counted_with_their_lateness() {
        let start = Instant::now();
        let deadline = start + Duration::from_millis(16);
        let snapshots = [
            snapshot(1, GeometryWaitOutcome::TimedOut { deadline }, 1),
            snapshot(2, GeometryWaitOutcome::Skipped, 2),
            returned(3),
        ];
        let arrivals = [
            arrival(start + LATE, 1, LATE, false),
            arrival(start + LATE * 2, 2, LATE, false),
            arrival(start + LATE * 3, 3, PROMPT, false),
        ];
        let judgment = judge(&snapshots, &arrivals, 2);
        assert_eq!(judgment.broken, []);
        assert_eq!(judgment.after_timeouts.count, 1);
        assert_eq!(judgment.after_timeouts.latencies, [LATE]);
        assert_eq!(judgment.while_skipping.count, 1);
    }

    #[test]
    fn a_trail_after_a_wait_that_ended_with_its_frame_breaks_the_promise() {
        let start = Instant::now();
        let deadline = start + Duration::from_millis(16);
        let snapshots = [
            snapshot(1, GeometryWaitOutcome::InTime, 1),
            snapshot(2, GeometryWaitOutcome::TimedOut { deadline }, 1),
            returned(3),
        ];
        let arrivals = [
            arrival(start, 1, PROMPT, false),
            arrival(start + PROMPT, 2, PROMPT, false),
        ];
        assert_eq!(
            judge(&snapshots, &arrivals, 2).broken,
            [
                BrokenPromise::TrailedAfterItsFrame {
                    snapshot: 0,
                    trail: 1
                },
                BrokenPromise::TrailedAfterItsFrame {
                    snapshot: 1,
                    trail: 1
                },
            ]
        );
    }

    #[test]
    fn a_snapshot_that_waited_may_trail_by_one_snapshot_but_no_more() {
        let deadline = Instant::now();
        let snapshots = [
            snapshot(1, GeometryWaitOutcome::TimedOut { deadline }, 1),
            snapshot(2, GeometryWaitOutcome::TimedOut { deadline }, 2),
            returned(3),
        ];
        assert_eq!(
            judge(&snapshots, &[], 2).broken,
            [BrokenPromise::TrailedBeyondOneWhileWaiting {
                snapshot: 1,
                trail: 2
            }]
        );
    }

    #[test]
    fn the_wait_stops_only_on_the_last_of_several_late_frames_in_a_row() {
        let start = Instant::now();
        let snapshots = [returned(5)];
        let stopped_after_late_frames = [
            arrival(start, 1, LATE, false),
            arrival(start, 2, LATE, false),
            arrival(start, 3, LATE, true),
        ];
        assert_eq!(judge(&snapshots, &stopped_after_late_frames, 0).broken, []);
        let stopped_after_a_prompt_frame = [
            arrival(start, 1, LATE, false),
            arrival(start, 2, PROMPT, false),
            arrival(start, 3, LATE, true),
        ];
        assert_eq!(
            judge(&snapshots, &stopped_after_a_prompt_frame, 0).broken,
            [BrokenPromise::StoppedWithoutLateFrames { arrival: 2 }]
        );
    }

    #[test]
    fn the_wait_returns_once_the_scene_stood_still() {
        let skipped_after = [
            snapshot(1, GeometryWaitOutcome::Skipped, 1),
            snapshot(2, GeometryWaitOutcome::Skipped, 1),
        ];
        assert_eq!(
            judge(&skipped_after, &[], 1).broken,
            [BrokenPromise::DidNotReturn { snapshot: 1 }]
        );
        let unchanged_after = [snapshot(1, GeometryWaitOutcome::Unchanged, 0)];
        assert_eq!(
            judge(&unchanged_after, &[], 0).broken,
            [BrokenPromise::ReturnUnchecked]
        );
    }
}
