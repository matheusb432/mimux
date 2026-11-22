//! Each key [the typing probe](super::keys) pressed, followed to the screen: the harness pressing
//! it, the program's terminal taking its bytes and echoing them, the render thread drawing the
//! first frame with that output, the canvas's snapshot taking that frame, and the compositor
//! presenting the snapshot's cycle. Every time is on `CLOCK_MONOTONIC` in microseconds, which
//! `GLib`'s monotonic clock, GDK's frame timings, and the harness's `PressKey` share.
//!
//! The terminal's output carries [a sequence](OutputSequence) from the terminal's reads through
//! the drawn frame to the snapshot, so a key matches the first drawn and taken frames whose
//! sequence is past the one current when its bytes were written. That frame holds the key's echo
//! only when no other output came between: the match is exact for loads without continuous
//! output, and under a flood the frame may hold other output before the echo.

use std::{collections::HashMap, fmt::Write as _};

use mimux_gui::tab_terminal::OutputSequence;
use serde::Serialize;

use super::report::{Presentation, Spread};

/// Key bytes the program's terminal took, after the reads up to `output_sequence`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct InputWrite {
    pub(super) handled_us: u64,
    pub(super) output_sequence: OutputSequence,
}

/// The first read of the program's terminal after key bytes were written.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct EchoRead {
    pub(super) echo_us: u64,
    pub(super) output_sequence: OutputSequence,
}

/// The render thread published the first frame showing the output up to `output_sequence`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct OutputDrawn {
    pub(super) output_sequence: OutputSequence,
    pub(super) drawn_us: u64,
}

/// The snapshot of the frame clock's cycle `frame` took the first frame showing the output up to
/// `output_sequence`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct OutputTaken {
    pub(super) output_sequence: OutputSequence,
    pub(super) taken_us: u64,
    pub(super) frame: i64,
}

/// What the terminal, the render thread, and the snapshots recorded of the output.
#[derive(Clone, Copy, Debug)]
pub(super) struct OutputTrail<'a> {
    pub(super) writes: &'a [InputWrite],
    pub(super) echoes: &'a [EchoRead],
    pub(super) drawn: &'a [OutputDrawn],
    pub(super) taken: &'a [OutputTaken],
    pub(super) presentations: &'a [Presentation],
}

/// One key's way to the screen; each step is `None` once one before it did not happen.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(super) struct KeyRecord {
    pub(super) pressed_us: u64,
    pub(super) handled_us: Option<u64>,
    pub(super) echo_us: Option<u64>,
    pub(super) drawn_us: Option<u64>,
    pub(super) taken_us: Option<u64>,
    /// The frame clock's cycle whose snapshot took the key's frame.
    pub(super) frame: Option<i64>,
    pub(super) presented_us: Option<u64>,
}

impl KeyRecord {
    fn pressed_to_presented_us(&self) -> Option<u64> {
        self.presented_us
            .map(|presented| presented.saturating_sub(self.pressed_us))
    }
}

/// Follows each key of `pressed_us` through `trail`: a key's bytes are the first write after
/// its press and before the next key's, and its echo, drawn, and taken frames the first whose
/// sequence is past that write's. `trail`'s lists hold sequences in increasing order, as they
/// were recorded.
pub(super) fn match_keys(pressed_us: &[u64], trail: OutputTrail<'_>) -> Vec<KeyRecord> {
    let mut pressed_us = pressed_us.to_vec();
    pressed_us.sort_unstable();
    let mut writes = trail.writes.to_vec();
    writes.sort_unstable_by_key(|write| write.handled_us);
    let presented: HashMap<i64, Option<u64>> = trail
        .presentations
        .iter()
        .map(|presentation| (presentation.counter, presentation.presented_us))
        .collect();
    let mut writes = writes.into_iter().peekable();
    pressed_us
        .iter()
        .enumerate()
        .map(|(index, &pressed)| {
            let next_pressed = pressed_us.get(index + 1).copied().unwrap_or(u64::MAX);
            while writes.next_if(|write| write.handled_us < pressed).is_some() {}
            let Some(write) = writes.next_if(|write| write.handled_us < next_pressed) else {
                return KeyRecord {
                    pressed_us: pressed,
                    ..KeyRecord::default()
                };
            };
            let after = write.output_sequence;
            let echo = first_past(trail.echoes, after, |echo| echo.output_sequence);
            let drawn = first_past(trail.drawn, after, |drawn| drawn.output_sequence);
            let taken = first_past(trail.taken, after, |taken| taken.output_sequence);
            KeyRecord {
                pressed_us: pressed,
                handled_us: Some(write.handled_us),
                echo_us: echo.map(|echo| echo.echo_us),
                drawn_us: drawn.map(|drawn| drawn.drawn_us),
                taken_us: taken.map(|taken| taken.taken_us),
                frame: taken.map(|taken| taken.frame),
                presented_us: taken
                    .and_then(|taken| presented.get(&taken.frame).copied().flatten()),
            }
        })
        .collect()
}

/// The first of `records`, which `sequence` orders, whose sequence is past `after`.
fn first_past<T>(
    records: &[T],
    after: OutputSequence,
    sequence: impl Fn(&T) -> OutputSequence,
) -> Option<&T> {
    records.get(records.partition_point(|record| sequence(record) <= after))
}

/// A spread in milliseconds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub(super) struct MillisecondSpread {
    pub(super) mean: f64,
    pub(super) p50: f64,
    pub(super) p95: f64,
    pub(super) p99: f64,
    pub(super) max: f64,
}

impl MillisecondSpread {
    /// The spread of `spread`'s microseconds in units of `unit_us` microseconds.
    #[expect(clippy::cast_precision_loss, reason = "microseconds fit in f64")]
    fn in_units(spread: Spread, unit_us: u64) -> Self {
        let unit = unit_us.max(1) as f64;
        Self {
            mean: spread.mean / unit,
            p50: spread.p50 as f64 / unit,
            p95: spread.p95 as f64 / unit,
            p99: spread.p99 as f64 / unit,
            max: spread.max as f64 / unit,
        }
    }
}

/// The mean time of each step of the keys' way to the screen, in milliseconds, over the keys
/// that took it; `None` where none did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub(super) struct SegmentMeans {
    pub(super) pressed_to_handled: Option<f64>,
    pub(super) handled_to_echo: Option<f64>,
    pub(super) echo_to_drawn: Option<f64>,
    pub(super) drawn_to_taken: Option<f64>,
    pub(super) taken_to_presented: Option<f64>,
}

/// What the keys' way to the screen took.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub(super) struct InputLatencyReport {
    pub(super) keys: usize,
    /// Keys whose bytes never reached the program's terminal, as when the window lacked focus.
    pub(super) unhandled: usize,
    /// Keys followed to a presented frame.
    pub(super) matched: usize,
    /// Keys followed to a frame a snapshot took whose cycle the compositor did not show, or
    /// whose presentation GDK did not time.
    pub(super) unpresented: usize,
    /// Whether the load writes no continuous output, so each key's frame holds its echo.
    pub(super) match_exact: bool,
    pub(super) pressed_to_presented_ms: MillisecondSpread,
    /// The same in refresh intervals.
    pub(super) pressed_to_presented_refreshes: MillisecondSpread,
    pub(super) segment_means_ms: SegmentMeans,
    /// Why typing stopped early, when it did.
    pub(super) problem: Option<String>,
}

impl InputLatencyReport {
    pub(super) fn new(
        keys: &[KeyRecord],
        refresh_us: u64,
        match_exact: bool,
        problem: Option<String>,
    ) -> Self {
        let presented: Vec<u64> = keys
            .iter()
            .filter_map(KeyRecord::pressed_to_presented_us)
            .collect();
        let spread = Spread::of(presented.clone());
        let mean = |step: fn(&KeyRecord) -> Option<(u64, u64)>| {
            let steps: Vec<u64> = keys
                .iter()
                .filter_map(step)
                .map(|(from, to)| to.saturating_sub(from))
                .collect();
            (!steps.is_empty()).then(|| Spread::of(steps).mean / 1_000.0)
        };
        Self {
            keys: keys.len(),
            unhandled: keys.iter().filter(|key| key.handled_us.is_none()).count(),
            matched: presented.len(),
            unpresented: keys
                .iter()
                .filter(|key| key.taken_us.is_some() && key.presented_us.is_none())
                .count(),
            match_exact,
            pressed_to_presented_ms: MillisecondSpread::in_units(spread, 1_000),
            pressed_to_presented_refreshes: MillisecondSpread::in_units(spread, refresh_us),
            segment_means_ms: SegmentMeans {
                pressed_to_handled: mean(|key| Some((key.pressed_us, key.handled_us?))),
                handled_to_echo: mean(|key| Some((key.handled_us?, key.echo_us?))),
                echo_to_drawn: mean(|key| Some((key.echo_us?, key.drawn_us?))),
                drawn_to_taken: mean(|key| Some((key.drawn_us?, key.taken_us?))),
                taken_to_presented: mean(|key| Some((key.taken_us?, key.presented_us?))),
            },
            problem,
        }
    }

    /// One clause for the run's log.
    pub(super) fn summary(&self) -> String {
        let exact = if self.match_exact {
            ""
        } else {
            ", inexact under continuous output"
        };
        format!(
            "{} keys, {} to the screen: key to photon p50 {:.1} p99 {:.1} ms{exact}",
            self.keys,
            self.matched,
            self.pressed_to_presented_ms.p50,
            self.pressed_to_presented_ms.p99,
        )
    }
}

/// The keys as tab-separated lines under a header, each step's time in microseconds and empty
/// where the key did not take it.
pub(super) fn keys_table(keys: &[KeyRecord]) -> String {
    let mut table = String::from(
        "pressed_us\thandled_us\techo_us\tdrawn_us\ttaken_us\tframe\tpresented_us\t\
         pressed_to_presented_us\n",
    );
    let cell = |value: Option<u64>| value.map_or_else(String::new, |value| value.to_string());
    for key in keys {
        // Writing to a string cannot fail.
        let _ = writeln!(
            table,
            "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
            key.pressed_us,
            cell(key.handled_us),
            cell(key.echo_us),
            cell(key.drawn_us),
            cell(key.taken_us),
            key.frame
                .map_or_else(String::new, |frame| frame.to_string()),
            cell(key.presented_us),
            cell(key.pressed_to_presented_us()),
        );
    }
    table
}

#[cfg(test)]
mod tests {
    use super::*;

    const REFRESH_US: u64 = 16_667;

    fn write(handled_us: u64, chunks: u64) -> InputWrite {
        InputWrite {
            handled_us,
            output_sequence: OutputSequence::new(chunks),
        }
    }

    fn echo(echo_us: u64, chunks: u64) -> EchoRead {
        EchoRead {
            echo_us,
            output_sequence: OutputSequence::new(chunks),
        }
    }

    fn drawn(drawn_us: u64, chunks: u64) -> OutputDrawn {
        OutputDrawn {
            output_sequence: OutputSequence::new(chunks),
            drawn_us,
        }
    }

    fn taken(taken_us: u64, chunks: u64, frame: i64) -> OutputTaken {
        OutputTaken {
            output_sequence: OutputSequence::new(chunks),
            taken_us,
            frame,
        }
    }

    #[test]
    fn a_key_takes_the_first_write_after_it_and_the_first_frames_past_that_write() {
        let writes = [write(1_100, 4), write(2_200, 5)];
        let echoes = [echo(1_150, 5), echo(2_250, 6)];
        let drawn = [drawn(900, 4), drawn(2_400, 6)];
        let taken = [taken(950, 4, 10), taken(2_500, 6, 12)];
        let presentations = [Presentation {
            counter: 12,
            presented_us: Some(9_000),
            refresh_us: REFRESH_US,
        }];
        // The third key's bytes never reached the terminal.
        let keys = match_keys(
            &[2_000, 1_000, 3_000],
            OutputTrail {
                writes: &writes,
                echoes: &echoes,
                drawn: &drawn,
                taken: &taken,
                presentations: &presentations,
            },
        );
        // The first key's write came before the frame of sequence 5 drew, so the frame of 6
        // shows it, as it shows the second key's.
        assert_eq!(
            keys,
            [
                KeyRecord {
                    pressed_us: 1_000,
                    handled_us: Some(1_100),
                    echo_us: Some(1_150),
                    drawn_us: Some(2_400),
                    taken_us: Some(2_500),
                    frame: Some(12),
                    presented_us: Some(9_000),
                },
                KeyRecord {
                    pressed_us: 2_000,
                    handled_us: Some(2_200),
                    echo_us: Some(2_250),
                    drawn_us: Some(2_400),
                    taken_us: Some(2_500),
                    frame: Some(12),
                    presented_us: Some(9_000),
                },
                KeyRecord {
                    pressed_us: 3_000,
                    ..KeyRecord::default()
                },
            ]
        );
        let report = InputLatencyReport::new(&keys, REFRESH_US, true, None);
        assert_eq!(
            (
                report.keys,
                report.unhandled,
                report.matched,
                report.unpresented
            ),
            (3, 1, 2, 0)
        );
        assert!((report.pressed_to_presented_ms.max - 8.0).abs() < 1e-9);
        assert!((report.pressed_to_presented_refreshes.p50 - 7_000.0 / 16_667.0).abs() < 1e-9);
        assert!(
            report
                .segment_means_ms
                .handled_to_echo
                .is_some_and(|mean| (mean - 0.05).abs() < 1e-9)
        );
    }

    #[test]
    fn a_write_before_its_key_or_a_frame_never_drawn_leaves_the_key_short_of_the_screen() {
        let writes = [write(500, 1), write(1_200, 1)];
        let taken = [taken(1_400, 2, 3)];
        let keys = match_keys(
            &[1_000],
            OutputTrail {
                writes: &writes,
                echoes: &[],
                drawn: &[],
                taken: &taken,
                presentations: &[],
            },
        );
        assert_eq!(keys[0].handled_us, Some(1_200));
        assert_eq!((keys[0].drawn_us, keys[0].taken_us), (None, Some(1_400)));
        let report = InputLatencyReport::new(&keys, REFRESH_US, false, None);
        assert_eq!((report.matched, report.unpresented), (0, 1));
        assert_eq!(
            keys_table(&keys).lines().nth(1),
            Some("1000\t1200\t\t\t1400\t3\t\t")
        );
    }
}
