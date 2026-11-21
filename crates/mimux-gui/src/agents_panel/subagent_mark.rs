//! How a row marks the subagents running for its agent: small harness marks circling its project
//! icon, which [the context ring](super::context_ring) draws, or trailing its session's name, as
//! the settings picker chose.

use std::{
    cell::Cell,
    f32::consts::{FRAC_PI_2, TAU},
    num::NonZeroU32,
    time::Duration,
};

use gtk4::prelude::*;
use mimux_gui::window_shell::agents::AgentRowSubagents;
use mimux_models::agents::AgentHarness;

use crate::harness_icon::harness_icon;

/// The most marks that circle an icon; past them the count shows at the icon's corner.
const ORBIT_MARKS_MAX: u8 = 5;
/// The most marks that trail a name; past them one mark shows with the count.
const TRAIL_MARKS_MAX: u8 = 3;
/// How long the orbit takes to turn once.
const ORBIT_TURN_US: i64 = 5_000_000;
/// How often a moving orbit redraws: often enough to look smooth at its pace, and well under the
/// display's rate.
pub(super) const ORBIT_FRAME_INTERVAL: Duration = Duration::from_millis(50);
const TRAIL_MARK_PX: i32 = 7;

/// The marks circling a row's icon.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct OrbitMarks {
    pub(super) harness: AgentHarness,
    pub(super) shown: u8,
    /// The count at the icon's corner, when more subagents run than marks circle it.
    pub(super) overflow: Option<NonZeroU32>,
}

impl OrbitMarks {
    pub(super) fn new(harness: AgentHarness, count: NonZeroU32) -> Self {
        let shown =
            u8::try_from(count.get()).map_or(ORBIT_MARKS_MAX, |count| count.min(ORBIT_MARKS_MAX));
        Self {
            harness,
            shown,
            overflow: (count.get() > u32::from(ORBIT_MARKS_MAX)).then_some(count),
        }
    }

    /// Where mark `index` stands, in radians clockwise from the top, once the orbit has turned by
    /// `phase`: the marks share the circle evenly.
    pub(super) fn angle(self, index: u8, phase: f32) -> f32 {
        (f32::from(index) / f32::from(self.shown)).mul_add(TAU, phase) - FRAC_PI_2
    }

    /// How far mark `index` has spun about its own center, in degrees, once the orbit has turned
    /// by `phase`: twice a turn, each mark at its own offset.
    pub(super) fn spin_degrees(index: u8, phase: f32) -> f32 {
        (phase / TAU).mul_add(720.0, f32::from(index) * 40.0)
    }
}

/// How far the orbit has turned at `time_us`, in radians.
pub(super) fn orbit_phase(time_us: i64) -> f32 {
    // Within one turn, well within f32.
    #[allow(clippy::cast_precision_loss)]
    let turned = time_us.rem_euclid(ORBIT_TURN_US) as f32 / ORBIT_TURN_US as f32;
    turned * TAU
}

/// The marks trailing a row's session name, and the count after them.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct TrailMarks {
    pub(super) shown: u8,
    /// Such as `×5`, when more subagents run than marks trail the name.
    pub(super) count: Option<String>,
}

impl TrailMarks {
    pub(super) fn new(count: NonZeroU32) -> Self {
        match u8::try_from(count.get()) {
            Ok(shown) if shown <= TRAIL_MARKS_MAX => Self { shown, count: None },
            _ => Self {
                shown: 1,
                count: Some(format!("×{count}")),
            },
        }
    }
}

/// The marks after a row's session name, which show while the trail is the chosen mark.
pub(super) struct SubagentTrail {
    pub(super) root: gtk4::Box,
    shown: Cell<Option<(AgentHarness, NonZeroU32)>>,
}

impl SubagentTrail {
    pub(super) fn new() -> Self {
        Self {
            root: gtk4::Box::builder()
                .orientation(gtk4::Orientation::Horizontal)
                .valign(gtk4::Align::Center)
                .visible(false)
                .css_classes(["agent-subagent-trail"])
                .build(),
            shown: Cell::default(),
        }
    }

    /// Shows `subagents` of `harness`, or hides the trail without any.
    pub(super) fn show(&self, harness: AgentHarness, subagents: Option<&AgentRowSubagents>) {
        self.root.set_visible(subagents.is_some());
        self.root
            .set_tooltip_text(subagents.map(|subagents| subagents.summary.as_str()));
        let shown = subagents.map(|subagents| (harness, subagents.count));
        if self.shown.replace(shown) == shown {
            return;
        }
        while let Some(child) = self.root.first_child() {
            self.root.remove(&child);
        }
        let Some((harness, count)) = shown else {
            return;
        };
        let marks = TrailMarks::new(count);
        for _ in 0..marks.shown {
            let mark = harness_icon(harness, TRAIL_MARK_PX);
            mark.set_has_tooltip(false);
            self.root.append(&mark);
        }
        if let Some(count) = marks.count {
            self.root.append(
                &gtk4::Label::builder()
                    .label(count)
                    .css_classes(["agent-subagent-count"])
                    .build(),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn count(count: u32) -> NonZeroU32 {
        NonZeroU32::new(count).unwrap()
    }

    #[test]
    fn up_to_five_marks_circle_the_icon_and_more_show_their_count_beside_them() {
        let orbit = |running| {
            let marks = OrbitMarks::new(AgentHarness::ClaudeCode, count(running));
            (marks.shown, marks.overflow.map(NonZeroU32::get))
        };
        assert_eq!(orbit(1), (1, None));
        assert_eq!(orbit(5), (5, None));
        assert_eq!(orbit(8), (5, Some(8)));
        assert_eq!(orbit(u32::MAX), (5, Some(u32::MAX)));
    }

    #[test]
    fn circling_marks_share_the_circle_evenly_from_the_top_as_the_orbit_turns() {
        let marks = OrbitMarks::new(AgentHarness::ClaudeCode, count(4));
        let angles: Vec<f32> = (0..4).map(|index| marks.angle(index, 0.0)).collect();
        let expected = [-FRAC_PI_2, 0.0, FRAC_PI_2, std::f32::consts::PI];
        for (angle, expected) in angles.iter().zip(expected) {
            assert!((angle - expected).abs() < 1e-5, "{angles:?}");
        }
        assert!((orbit_phase(ORBIT_TURN_US / 4) - FRAC_PI_2).abs() < 1e-5);
        assert!((orbit_phase(ORBIT_TURN_US * 3) - 0.0).abs() < 1e-5);
    }

    #[test]
    fn up_to_three_marks_trail_the_name_and_more_show_one_with_their_count() {
        assert_eq!(
            TrailMarks::new(count(3)),
            TrailMarks {
                shown: 3,
                count: None
            }
        );
        assert_eq!(
            TrailMarks::new(count(5)),
            TrailMarks {
                shown: 1,
                count: Some("×5".to_owned())
            }
        );
    }
}
