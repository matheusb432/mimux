//! The monitors the desk windows live on. Each window remembers its monitor by name, so when a
//! monitor joins or leaves beside it, the window moves with its own monitor instead of staying
//! at root coordinates that now belong to another one.

use serde::{Deserialize, Serialize};

use super::place::ScreenRect;

/// A monitor's name as the X server reports it, usually its connector, such as `DP-1`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(transparent)]
pub(super) struct MonitorName(String);

impl MonitorName {
    pub(super) fn new(name: String) -> Self {
        Self(name)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub(super) struct Monitor {
    pub(super) name: MonitorName,
    pub(super) rect: ScreenRect,
}

/// Every monitor a window can be on, in root coordinates, one of them primary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct MonitorLayout {
    monitors: Vec<Monitor>,
    primary_index: usize,
}

impl MonitorLayout {
    /// The monitors with an area, the first flagged one primary, or the first one when none is
    /// flagged; `None` while no monitor has an area, as when every display sleeps.
    pub(super) fn new(monitors: Vec<(Monitor, bool)>) -> Option<Self> {
        let monitors: Vec<(Monitor, bool)> = monitors
            .into_iter()
            .filter(|(monitor, _)| monitor.rect.width > 0 && monitor.rect.height > 0)
            .collect();
        let primary_index = monitors
            .iter()
            .position(|(_, is_primary)| *is_primary)
            .unwrap_or_default();
        let monitors: Vec<Monitor> = monitors.into_iter().map(|(monitor, _)| monitor).collect();
        (!monitors.is_empty()).then_some(Self {
            monitors,
            primary_index,
        })
    }

    pub(super) fn primary(&self) -> &Monitor {
        &self.monitors[self.primary_index]
    }

    pub(super) fn containing(&self, point: (i64, i64)) -> Option<&Monitor> {
        self.monitors
            .iter()
            .find(|monitor| monitor.rect.contains(point))
    }

    /// The monitor holding `point`, or the primary monitor when none does.
    pub(super) fn at(&self, point: (i64, i64)) -> &Monitor {
        self.containing(point).unwrap_or_else(|| self.primary())
    }

    /// Where the monitor named `name` is now, or the primary monitor once it is gone.
    pub(super) fn find(&self, name: &MonitorName) -> &Monitor {
        self.monitors
            .iter()
            .find(|monitor| monitor.name == *name)
            .unwrap_or_else(|| self.primary())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(name: &str, x: i32, width: u32) -> Monitor {
        Monitor {
            name: MonitorName::new(name.into()),
            rect: ScreenRect {
                x,
                y: 0,
                width,
                height: 1080,
            },
        }
    }

    #[test]
    fn a_monitor_is_found_by_name_after_another_joins_beside_it() {
        let alone = MonitorLayout::new(vec![(monitor("DP-1", 0, 1920), true)]).unwrap();
        let joined = MonitorLayout::new(vec![
            (monitor("DP-2", 0, 2560), false),
            (monitor("DP-1", 2560, 1920), true),
        ])
        .unwrap();

        let primary = alone.primary();
        assert_eq!(joined.at((960, 540)).name, MonitorName::new("DP-2".into()));
        assert_eq!(joined.find(&primary.name), &monitor("DP-1", 2560, 1920));
        assert_eq!(alone.find(&MonitorName::new("DP-2".into())), primary);
    }

    #[test]
    fn the_first_monitor_is_primary_when_none_is_flagged() {
        let layout = MonitorLayout::new(vec![
            (monitor("left", 0, 1024), false),
            (monitor("right", 1024, 1280), false),
        ])
        .unwrap();

        assert_eq!(layout.primary(), &monitor("left", 0, 1024));
        assert_eq!(layout.at((5000, 0)), layout.primary());
        assert!(MonitorLayout::new(Vec::new()).is_none());
    }

    #[test]
    fn a_monitor_without_an_area_is_no_place_for_a_window() {
        let layout = MonitorLayout::new(vec![
            (monitor("DP-1", 0, 0), true),
            (monitor("DP-2", 0, 2560), false),
        ])
        .unwrap();

        assert_eq!(layout.primary(), &monitor("DP-2", 0, 2560));
        assert_eq!(
            layout.find(&MonitorName::new("DP-1".into())),
            layout.primary()
        );
        assert!(MonitorLayout::new(vec![(monitor("DP-1", 0, 0), true)]).is_none());
    }
}
