//! Where the quake docks: the screen edge, its share of the work area, the monitor it shows on,
//! whether it hides when focus leaves, and the sizes the user resized it to on each monitor.

use std::{fmt, str::FromStr};

use thiserror::Error;

/// The screen edge the quake docks to and slides in from.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum QuakeEdge {
    Top,
    #[default]
    Right,
    Bottom,
    Left,
}

impl QuakeEdge {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Top => "top",
            Self::Right => "right",
            Self::Bottom => "bottom",
            Self::Left => "left",
        }
    }

    /// Whether the quake's depth runs across the screen, as a left or right dock's does.
    #[must_use]
    pub const fn is_vertical(self) -> bool {
        matches!(self, Self::Right | Self::Left)
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Error)]
#[error("a quake edge is `top`, `right`, `bottom`, or `left`")]
pub struct QuakeEdgeError;

impl FromStr for QuakeEdge {
    type Err = QuakeEdgeError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        [Self::Top, Self::Right, Self::Bottom, Self::Left]
            .into_iter()
            .find(|edge| edge.as_str() == text)
            .ok_or(QuakeEdgeError)
    }
}

/// The monitor a hidden quake shows on when summoned.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum QuakeMonitorPolicy {
    /// The primary monitor.
    #[default]
    Primary,
    /// The monitor under the pointer.
    Pointer,
    /// The monitor of the window that has focus, else the pointer's.
    Focus,
}

impl QuakeMonitorPolicy {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Primary => "primary",
            Self::Pointer => "pointer",
            Self::Focus => "focus",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Error)]
#[error("a quake monitor policy is `primary`, `pointer`, or `focus`")]
pub struct QuakeMonitorPolicyError;

impl FromStr for QuakeMonitorPolicy {
    type Err = QuakeMonitorPolicyError;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        [Self::Primary, Self::Pointer, Self::Focus]
            .into_iter()
            .find(|policy| policy.as_str() == text)
            .ok_or(QuakeMonitorPolicyError)
    }
}

/// A share of a monitor's work area along one axis, in thousandths, from a tenth to all of it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WorkAreaFraction(u16);

#[derive(Clone, Debug, Eq, PartialEq, Error)]
#[error(
    "a share of the work area runs from {} to {} percent",
    WorkAreaFraction::PERMILLE_MIN / 10,
    WorkAreaFraction::PERMILLE_MAX / 10
)]
pub struct WorkAreaFractionError;

impl WorkAreaFraction {
    pub const PERMILLE_MIN: u16 = 100;
    pub const PERMILLE_MAX: u16 = 1000;
    pub const FULL: Self = Self(Self::PERMILLE_MAX);

    pub const fn try_from_percent(percent: u16) -> Result<Self, WorkAreaFractionError> {
        let Some(permille) = percent.checked_mul(10) else {
            return Err(WorkAreaFractionError);
        };
        if permille < Self::PERMILLE_MIN || permille > Self::PERMILLE_MAX {
            return Err(WorkAreaFractionError);
        }
        Ok(Self(permille))
    }

    /// The share nearest `ratio`, a measured size over its work area's, held within the bounds,
    /// as a resize past them leaves it; `None` when `ratio` is not a number.
    #[must_use]
    pub fn clamped_from_ratio(ratio: f64) -> Option<Self> {
        if !ratio.is_finite() {
            return None;
        }
        let permille = (ratio * 1000.0)
            .round()
            .clamp(f64::from(Self::PERMILLE_MIN), f64::from(Self::PERMILLE_MAX));
        // The clamp keeps the value within u16.
        #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        Some(Self(permille as u16))
    }

    pub const fn try_from_permille(permille: u16) -> Result<Self, WorkAreaFractionError> {
        if permille < Self::PERMILLE_MIN || permille > Self::PERMILLE_MAX {
            return Err(WorkAreaFractionError);
        }
        Ok(Self(permille))
    }

    #[must_use]
    pub const fn permille(self) -> u16 {
        self.0
    }

    #[must_use]
    pub fn ratio(self) -> f64 {
        f64::from(self.0) / 1000.0
    }
}

/// The quake's size as shares of its monitor's work area.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct QuakeSize {
    pub width: WorkAreaFraction,
    pub height: WorkAreaFraction,
}

impl QuakeSize {
    /// Two fifths of the work area deep, along the whole edge.
    #[must_use]
    pub const fn default_for(edge: QuakeEdge) -> Self {
        let depth = WorkAreaFraction(400);
        if edge.is_vertical() {
            Self {
                width: depth,
                height: WorkAreaFraction::FULL,
            }
        } else {
            Self {
                width: WorkAreaFraction::FULL,
                height: depth,
            }
        }
    }
}

/// Where and how the quake docks, as Mimux's configuration sets it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct QuakePlacement {
    pub edge: QuakeEdge,
    pub size: QuakeSize,
    pub monitor: QuakeMonitorPolicy,
    /// Whether the quake hides when focus moves to another window on its monitor.
    pub autohide: bool,
}

impl Default for QuakePlacement {
    fn default() -> Self {
        let edge = QuakeEdge::default();
        Self {
            edge,
            size: QuakeSize::default_for(edge),
            monitor: QuakeMonitorPolicy::default(),
            autohide: false,
        }
    }
}

/// A monitor's connector name, such as `DP-1` or `eDP-1`, which keys the size remembered for it.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct MonitorConnector(String);

#[derive(Clone, Debug, Eq, PartialEq, Error)]
#[error(
    "a monitor connector is 1 to {} printable characters",
    MonitorConnector::LEN_MAX
)]
pub struct MonitorConnectorError;

impl MonitorConnector {
    pub const LEN_MAX: usize = 64;

    pub fn try_new(connector: String) -> Result<Self, MonitorConnectorError> {
        let printable = connector
            .chars()
            .all(|character| !character.is_control() && !character.is_whitespace());
        if connector.is_empty() || connector.len() > Self::LEN_MAX || !printable {
            return Err(MonitorConnectorError);
        }
        Ok(Self(connector))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for MonitorConnector {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// Monitors whose resized quake size is remembered; the least recently resized one goes first.
pub const QUAKE_SIZE_MEMORY_MAX: usize = 16;

/// The size the user last resized the quake to on each monitor, least recently resized first.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct QuakeSizeMemory(Vec<(MonitorConnector, QuakeSize)>);

impl QuakeSizeMemory {
    /// Keeps the first [`QUAKE_SIZE_MEMORY_MAX`] distinct connectors' sizes from `entries`, least
    /// recently resized first; a repeated connector keeps its later size.
    pub fn from_entries(entries: impl IntoIterator<Item = (MonitorConnector, QuakeSize)>) -> Self {
        let mut memory = Self::default();
        for (connector, size) in entries {
            memory.remember(connector, size);
        }
        memory
    }

    /// Remembers `size` for `connector`, as its most recent resize; returns whether it changed.
    pub fn remember(&mut self, connector: MonitorConnector, size: QuakeSize) -> bool {
        if self.0.last() == Some(&(connector.clone(), size)) {
            return false;
        }
        self.0.retain(|(known, _)| *known != connector);
        if self.0.len() == QUAKE_SIZE_MEMORY_MAX {
            self.0.remove(0);
        }
        self.0.push((connector, size));
        true
    }

    #[must_use]
    pub fn size_for(&self, connector: &MonitorConnector) -> Option<QuakeSize> {
        self.0
            .iter()
            .find_map(|(known, size)| (known == connector).then_some(*size))
    }

    pub fn iter(&self) -> impl Iterator<Item = &(MonitorConnector, QuakeSize)> {
        self.0.iter()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn connector(name: &str) -> MonitorConnector {
        MonitorConnector::try_new(name.to_owned()).unwrap()
    }

    fn size(width: u16, height: u16) -> QuakeSize {
        QuakeSize {
            width: WorkAreaFraction::try_from_permille(width).unwrap(),
            height: WorkAreaFraction::try_from_permille(height).unwrap(),
        }
    }

    #[test]
    fn edges_and_monitor_policies_parse_their_names_only() {
        for edge in [
            QuakeEdge::Top,
            QuakeEdge::Right,
            QuakeEdge::Bottom,
            QuakeEdge::Left,
        ] {
            assert_eq!(edge.as_str().parse(), Ok(edge));
        }
        assert_eq!("Right".parse::<QuakeEdge>(), Err(QuakeEdgeError));
        for policy in [
            QuakeMonitorPolicy::Primary,
            QuakeMonitorPolicy::Pointer,
            QuakeMonitorPolicy::Focus,
        ] {
            assert_eq!(policy.as_str().parse(), Ok(policy));
        }
        assert_eq!(
            "mouse".parse::<QuakeMonitorPolicy>(),
            Err(QuakeMonitorPolicyError)
        );
    }

    #[test]
    fn the_default_docks_right_two_fifths_wide_and_full_height_on_the_primary_monitor() {
        let placement = QuakePlacement::default();
        assert_eq!(placement.edge, QuakeEdge::Right);
        assert_eq!(placement.size, size(400, 1000));
        assert_eq!(placement.monitor, QuakeMonitorPolicy::Primary);
        assert!(!placement.autohide);
        assert_eq!(QuakeSize::default_for(QuakeEdge::Top), size(1000, 400));
    }

    #[test]
    fn shares_hold_between_a_tenth_and_the_whole_work_area() {
        assert_eq!(
            WorkAreaFraction::try_from_percent(40).map(WorkAreaFraction::permille),
            Ok(400)
        );
        assert_eq!(
            WorkAreaFraction::try_from_percent(9),
            Err(WorkAreaFractionError)
        );
        assert_eq!(
            WorkAreaFraction::try_from_percent(101),
            Err(WorkAreaFractionError)
        );
        assert_eq!(
            WorkAreaFraction::try_from_percent(u16::MAX),
            Err(WorkAreaFractionError)
        );
        let clamped =
            |ratio| WorkAreaFraction::clamped_from_ratio(ratio).map(WorkAreaFraction::permille);
        assert_eq!(clamped(0.3333), Some(333));
        assert_eq!(clamped(0.02), Some(100));
        assert_eq!(clamped(1.7), Some(1000));
        assert_eq!(clamped(f64::NAN), None);
        assert_eq!(clamped(f64::INFINITY), None);
    }

    #[test]
    fn connectors_are_short_printable_names() {
        assert_eq!(connector("eDP-1").as_str(), "eDP-1");
        for invalid in [
            "",
            "DP 1",
            "DP-1\n",
            &"x".repeat(MonitorConnector::LEN_MAX + 1),
        ] {
            assert_eq!(
                MonitorConnector::try_new(invalid.to_owned()),
                Err(MonitorConnectorError),
                "{invalid:?}"
            );
        }
    }

    #[test]
    fn size_memory_keeps_each_monitors_latest_resize_and_drops_the_stalest_past_its_bound() {
        let mut memory = QuakeSizeMemory::default();
        assert!(memory.remember(connector("eDP-1"), size(400, 1000)));
        assert!(memory.remember(connector("DP-1"), size(300, 1000)));
        assert!(memory.remember(connector("eDP-1"), size(500, 900)));
        assert!(!memory.remember(connector("eDP-1"), size(500, 900)));
        assert_eq!(memory.size_for(&connector("eDP-1")), Some(size(500, 900)));
        assert_eq!(memory.size_for(&connector("HDMI-1")), None);
        let order: Vec<_> = memory.iter().map(|(known, _)| known.as_str()).collect();
        assert_eq!(order, ["DP-1", "eDP-1"]);

        for index in 0..QUAKE_SIZE_MEMORY_MAX {
            memory.remember(connector(&format!("DP-{}", index + 10)), size(400, 1000));
        }
        assert_eq!(memory.iter().count(), QUAKE_SIZE_MEMORY_MAX);
        assert_eq!(memory.size_for(&connector("DP-1")), None);
        assert_eq!(memory.size_for(&connector("eDP-1")), None);

        let restored = QuakeSizeMemory::from_entries([
            (connector("DP-1"), size(300, 1000)),
            (connector("DP-1"), size(350, 1000)),
        ]);
        assert_eq!(restored.size_for(&connector("DP-1")), Some(size(350, 1000)));
        assert_eq!(restored.iter().count(), 1);
    }
}
