//! `mimux-gui dev-terminal --pacing-check-seconds`: measures how often an animated custom shader
//! presents frames at its `custom-shader-fps` target, from the window's frame clock timings of the
//! cycles whose terminal canvas took a new frame, and fails when the presented rate or the
//! refreshes between frames miss the rate the target gives on the monitor's refresh. With
//! `--pacing-spinner` a spinner beside the terminal keeps the frame clock painting every refresh,
//! and only the cycles that showed a new terminal frame count.
//!
//! Single frames land a refresh early or late in a headless compositor, so the check holds the
//! mean rate and the median spacing, and reports the share of spacings on the cadence without
//! failing on it.

use std::{
    cell::{Cell, RefCell},
    collections::BTreeSet,
    num::{NonZeroU32, NonZeroU64},
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use gtk4::{gdk, glib, prelude::*};
use mimux_models::ghostty::config::ShaderFrameRate;

use crate::{
    frame_probe::{FrameProbe, RenderStage, SnapshotStage},
    shader_animation::shader_frame_interval,
    terminal_canvas::TerminalCanvas,
};

/// Lets the window settle, its shader compile, and the clock's refresh estimate form.
const SETTLE_DURATION: Duration = Duration::from_secs(1);
const PRESENTATIONS_MAX: usize = 20_000;
/// How far the presented rate may stray from the expected one, in percent of it.
const RATE_TOLERANCE_PERCENT: u64 = 10;
const MICROSECONDS_PER_SECOND: u64 = 1_000_000;
const MILLIHERTZ_PER_MICROSECOND_PERIOD: u64 = 1_000_000_000;

/// How long the check measures, once the window settled.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PacingCheckDuration(NonZeroU64);

impl PacingCheckDuration {
    pub(crate) const fn new(seconds: NonZeroU64) -> Self {
        Self(seconds)
    }

    fn as_duration(self) -> Duration {
        Duration::from_secs(self.0.get())
    }
}

/// The check's outcome, which the window's process turns into its exit status.
pub(crate) type PacingVerdict = Rc<Cell<Option<bool>>>;

/// A frame's presentation on `GLib`'s monotonic clock, in microseconds, and the refresh period the
/// frame clock estimated for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Presentation {
    time_us: u64,
    refresh_us: u64,
}

/// What the presented frames show against the rate `custom-shader-fps` gives.
#[derive(Debug, PartialEq)]
struct PacingReport {
    frames: usize,
    refresh_us: u64,
    expected_interval_us: u64,
    measured_interval_us: u64,
    spacing_median_us: u64,
    on_cadence_percent: u64,
}

impl PacingReport {
    /// `None` without two presentations or a refresh estimate, or for an uncapped rate.
    fn from_presentations(presentations: &[Presentation], rate: ShaderFrameRate) -> Option<Self> {
        let (first, last) = (presentations.first()?, presentations.last()?);
        let span_us = last.time_us.checked_sub(first.time_us)?;
        let spacings: Vec<u64> = presentations
            .windows(2)
            .map(|pair| pair[1].time_us.saturating_sub(pair[0].time_us))
            .collect();
        let mut sorted = spacings.clone();
        sorted.sort_unstable();
        let spacing_median_us = *sorted.get(sorted.len() / 2)?;
        let mut refreshes: Vec<u64> = presentations
            .iter()
            .map(|presentation| presentation.refresh_us)
            .filter(|refresh| *refresh > 0)
            .collect();
        refreshes.sort_unstable();
        let refresh_us = *refreshes.get(refreshes.len() / 2)?;
        let refresh_millihertz =
            NonZeroU32::new(u32::try_from(MILLIHERTZ_PER_MICROSECOND_PERIOD / refresh_us).ok()?)?;
        let expected_interval_us =
            u64::try_from(shader_frame_interval(rate, Some(refresh_millihertz))?.as_micros())
                .ok()?;
        let expected_refreshes = refreshes_in(expected_interval_us, refresh_us);
        let on_cadence = spacings
            .iter()
            .filter(|spacing| refreshes_in(**spacing, refresh_us) == expected_refreshes)
            .count();
        Some(Self {
            frames: presentations.len(),
            refresh_us,
            expected_interval_us,
            measured_interval_us: span_us / u64::try_from(spacings.len()).ok()?,
            spacing_median_us,
            on_cadence_percent: u64::try_from(on_cadence * 100 / spacings.len()).ok()?,
        })
    }

    fn passes(&self) -> bool {
        let rate_off_us = self
            .measured_interval_us
            .abs_diff(self.expected_interval_us);
        rate_off_us * 100 <= self.expected_interval_us * RATE_TOLERANCE_PERCENT
            && refreshes_in(self.spacing_median_us, self.refresh_us)
                == refreshes_in(self.expected_interval_us, self.refresh_us)
    }

    fn summary(&self) -> String {
        format!(
            "{} frames at {} fps where the target gives {} on a {} Hz refresh; median spacing {} \
             refreshes, expected {}; {}% of spacings on the cadence",
            self.frames,
            rate_text(self.measured_interval_us, 10),
            rate_text(self.expected_interval_us, 10),
            rate_text(self.refresh_us, 100),
            refreshes_in(self.spacing_median_us, self.refresh_us),
            refreshes_in(self.expected_interval_us, self.refresh_us),
            self.on_cadence_percent,
        )
    }
}

/// The rate of one event every `interval_us`, in decimal with as many places as `scale` has zeros.
fn rate_text(interval_us: u64, scale: u64) -> String {
    let scaled = (scale * MICROSECONDS_PER_SECOND + interval_us / 2) / interval_us.max(1);
    let places = scale.ilog10() as usize;
    format!("{}.{:0places$}", scaled / scale, scaled % scale)
}

/// `interval_us` in whole refreshes, to the nearest.
fn refreshes_in(interval_us: u64, refresh_us: u64) -> u64 {
    (interval_us + refresh_us / 2) / refresh_us.max(1)
}

/// Measures the presentations of the window's frames that showed a new frame of `canvas` for
/// `duration` once it settled, prints the report, records the verdict, and closes the window.
pub(crate) fn check(
    window: &gtk4::ApplicationWindow,
    canvas: &TerminalCanvas,
    rate: ShaderFrameRate,
    duration: PacingCheckDuration,
    verdict: &PacingVerdict,
) {
    let verdict = verdict.clone();
    let window = window.downgrade();
    let canvas = canvas.downgrade();
    glib::timeout_add_local_once(SETTLE_DURATION, move || {
        let (Some(window), Some(canvas)) = (window.upgrade(), canvas.upgrade()) else {
            return;
        };
        let Some(clock) = window.frame_clock() else {
            eprintln!("the pacing check found no frame clock on the window");
            verdict.set(Some(false));
            window.close();
            return;
        };
        let taken = Arc::new(AtomicBool::new(false));
        canvas.set_frame_probe(Some(Arc::new(TakenFrameProbe(Arc::clone(&taken)))));
        let recorder = Rc::new(RefCell::new(PresentationRecorder::new(
            clock.frame_counter() + 1,
        )));
        let handler = clock.connect_after_paint(glib::clone!(
            #[strong]
            recorder,
            move |clock| {
                recorder
                    .borrow_mut()
                    .cycle_ended(clock, taken.swap(false, Ordering::Relaxed));
            }
        ));
        glib::timeout_add_local_once(duration.as_duration(), move || {
            clock.disconnect(handler);
            canvas.set_frame_probe(None);
            let presentations = &recorder.borrow().presentations;
            let report = PacingReport::from_presentations(presentations, rate);
            if let Some(report) = &report {
                println!("{}", report.summary());
            } else {
                println!(
                    "the pacing check saw {} presented terminal frames and no refresh estimate, \
                     or an uncapped rate",
                    presentations.len()
                );
            }
            verdict.set(Some(report.as_ref().is_some_and(PacingReport::passes)));
            window.close();
        });
    });
}

/// Hears whether the canvas's snapshot took a new terminal frame.
struct TakenFrameProbe(Arc<AtomicBool>);

impl FrameProbe for TakenFrameProbe {
    fn render_stage_ended(&self, _gl: &glow::Context, _stage: RenderStage) {}

    fn snapshot_stage_ended(&self, stage: SnapshotStage) {
        if stage == SnapshotStage::Built {
            self.0.store(true, Ordering::Relaxed);
        }
    }
}

/// The presentations of the frame clock's cycles that showed a new terminal frame.
struct PresentationRecorder {
    /// The first cycle whose timings are still to read.
    next_counter: i64,
    /// The cycles that showed a new terminal frame and whose timings are still to read.
    terminal_cycles: BTreeSet<i64>,
    presentations: Vec<Presentation>,
}

impl PresentationRecorder {
    const fn new(first_counter: i64) -> Self {
        Self {
            next_counter: first_counter,
            terminal_cycles: BTreeSet::new(),
            presentations: Vec::new(),
        }
    }

    /// Notes whether the cycle that just ended `showed_terminal_frame`, and reads the timings of
    /// every cycle since the last one read that the clock has completed.
    fn cycle_ended(&mut self, clock: &gdk::FrameClock, showed_terminal_frame: bool) {
        if showed_terminal_frame && self.presentations.len() < PRESENTATIONS_MAX {
            self.terminal_cycles.insert(clock.frame_counter());
        }
        let mut counter = self.next_counter.max(clock.history_start());
        while counter <= clock.frame_counter() {
            let Some(timings) = clock
                .timings(counter)
                .filter(gdk::FrameTimings::is_complete)
            else {
                break;
            };
            let presentation = (
                u64::try_from(timings.presentation_time()),
                u64::try_from(timings.refresh_interval()),
            );
            if self.terminal_cycles.remove(&counter)
                && let (Ok(time_us @ 1..), Ok(refresh_us)) = presentation
                && self.presentations.len() < PRESENTATIONS_MAX
            {
                self.presentations.push(Presentation {
                    time_us,
                    refresh_us,
                });
            }
            counter += 1;
        }
        self.next_counter = counter;
        self.terminal_cycles = self.terminal_cycles.split_off(&self.next_counter);
    }
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU16;

    use super::*;

    const REFRESH_144_US: u64 = 6_944;

    fn presentations(spacings_in_refreshes: &[u64]) -> Vec<Presentation> {
        let mut time_us = 1_000_000;
        let mut presentations = vec![Presentation {
            time_us,
            refresh_us: REFRESH_144_US,
        }];
        for refreshes in spacings_in_refreshes {
            time_us += refreshes * REFRESH_144_US;
            presentations.push(Presentation {
                time_us,
                refresh_us: REFRESH_144_US,
            });
        }
        presentations
    }

    fn capped(frames_per_second: u16) -> ShaderFrameRate {
        ShaderFrameRate::Target(NonZeroU16::new(frames_per_second).unwrap())
    }

    #[test]
    fn a_cap_of_48_on_144_hz_passes_every_third_refresh_with_some_frames_a_refresh_off() {
        let mut spacings = vec![3; 90];
        spacings.extend([2, 4, 2, 4, 2, 4, 2, 4, 2, 4]);
        let report =
            PacingReport::from_presentations(&presentations(&spacings), capped(48)).unwrap();
        assert_eq!(report.on_cadence_percent, 90);
        assert!(report.passes(), "{}", report.summary());
    }

    #[test]
    fn frames_on_every_refresh_or_every_fourth_fail_a_cap_of_48_on_144_hz() {
        for spacing in [1, 4] {
            let report =
                PacingReport::from_presentations(&presentations(&vec![spacing; 100]), capped(48))
                    .unwrap();
            assert!(!report.passes(), "{}", report.summary());
        }
    }

    #[test]
    fn a_median_on_the_cadence_still_fails_when_dropped_frames_slow_the_rate() {
        let mut spacings = vec![3; 60];
        spacings.extend(vec![6; 40]);
        let report =
            PacingReport::from_presentations(&presentations(&spacings), capped(48)).unwrap();
        assert!(!report.passes(), "{}", report.summary());
    }

    #[test]
    fn rates_print_with_their_places() {
        assert_eq!(rate_text(20_833, 10), "48.0");
        assert_eq!(rate_text(REFRESH_144_US, 100), "144.01");
    }

    #[test]
    fn an_uncapped_rate_or_a_lone_frame_gives_no_report() {
        assert!(
            PacingReport::from_presentations(&presentations(&[1; 10]), ShaderFrameRate::Uncapped)
                .is_none()
        );
        assert!(PacingReport::from_presentations(&presentations(&[]), capped(48)).is_none());
    }
}
