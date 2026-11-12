//! The quake's side of its dock in Mimux's GNOME Shell extension: the placement it asks for, the
//! size the user resized it to on each monitor, and its pin. The quake serves these as
//! `io.github.mimux.Quake1` and asks the extension's `io.github.mimux.Shell1` to show it; [the
//! extension's guide](../../../../docs/agents/gnome-shell.md) owns the contract.

use std::{path::Path, time::Duration};

use gtk4::glib::{self, VariantDict, prelude::*};
use mimux_models::{
    connections::ConfiguredServerPort,
    quake::placement::{
        MonitorConnector, QuakePlacement, QuakeSize, QuakeSizeMemory, WorkAreaFraction,
    },
};
use mimux_wire::quake::{SavedQuakeSize, SavedQuakeSizes};
use thiserror::Error;

use crate::port_state_file::PortStateFile;

/// The quake's interface, served at its application's object path.
pub const QUAKE_INTERFACE: &str = "io.github.mimux.Quake1";
/// The contract version both sides report, so either can tell an older peer after `just update`
/// replaced the quake while GNOME Shell keeps the extension it loaded.
pub const DOCK_CONTRACT_VERSION: u32 = 1;
/// GNOME Shell's bus name, on whose connection the extension serves [`SHELL_INTERFACE`].
pub const SHELL_BUS_NAME: &str = "org.gnome.Shell";
pub const SHELL_PATH: &str = "/io/github/mimux/Shell";
pub const SHELL_INTERFACE: &str = "io.github.mimux.Shell1";
/// How long the quake waits for the extension to answer before presenting itself.
pub const SHELL_CALL_TIMEOUT: Duration = Duration::from_secs(1);

/// How long focus stays elsewhere before autohide hides the quake, so focus flicker does not.
const AUTOHIDE_DELAY: Duration = Duration::from_millis(300);
/// The slides follow the prior art: about 200 milliseconds in, and faster out.
const SLIDE_IN: Duration = Duration::from_millis(180);
const SLIDE_OUT: Duration = Duration::from_millis(130);

/// Placement, size memory, and pin, which the window serves to the extension.
pub struct QuakeDock {
    placement: QuakePlacement,
    sizes: QuakeSizeMemory,
    sizes_file: QuakeSizesFile,
    pinned: bool,
}

impl QuakeDock {
    /// The dock for `placement`, with the sizes the user resized the quake to on each monitor,
    /// and why reading them failed, which leaves none remembered.
    #[must_use]
    pub fn load(
        configuration: &Path,
        port: ConfiguredServerPort,
        placement: QuakePlacement,
    ) -> (Self, Option<anyhow::Error>) {
        let sizes_file = QuakeSizesFile::new(configuration, port);
        let (sizes, failure) = match sizes_file.load() {
            Ok(sizes) => (sizes, None),
            Err(error) => (QuakeSizeMemory::default(), Some(error)),
        };
        let dock = Self {
            placement,
            sizes,
            sizes_file,
            pinned: false,
        };
        (dock, failure)
    }

    #[must_use]
    pub const fn placement(&self) -> &QuakePlacement {
        &self.placement
    }

    #[must_use]
    pub const fn pinned(&self) -> bool {
        self.pinned
    }

    /// Pins or unpins the quake; returns whether that changed it.
    pub fn set_pinned(&mut self, pinned: bool) -> bool {
        std::mem::replace(&mut self.pinned, pinned) != pinned
    }

    /// The `Placement` property: `a{sv}` with the configured placement, the motion and autohide
    /// timings, and `sizes`, `a{s(dd)}`, the remembered shares per monitor connector.
    #[must_use]
    pub fn placement_variant(&self) -> glib::Variant {
        let placement = &self.placement;
        let dict = VariantDict::new(None);
        dict.insert("edge", placement.edge.as_str());
        dict.insert("width", placement.size.width.ratio());
        dict.insert("height", placement.size.height.ratio());
        dict.insert("monitor", placement.monitor.as_str());
        dict.insert("autohide", placement.autohide);
        dict.insert("autohide-delay-ms", milliseconds(AUTOHIDE_DELAY));
        dict.insert("slide-in-ms", milliseconds(SLIDE_IN));
        dict.insert("slide-out-ms", milliseconds(SLIDE_OUT));
        let sizes: std::collections::HashMap<String, (f64, f64)> = self
            .sizes
            .iter()
            .map(|(connector, size)| {
                (
                    connector.as_str().to_owned(),
                    (size.width.ratio(), size.height.ratio()),
                )
            })
            .collect();
        dict.insert_value("sizes", &sizes.to_variant());
        dict.end()
    }

    /// Remembers the size a `ResizedTo` call reports for its monitor and saves it; returns
    /// whether the remembered sizes changed.
    pub fn resized_to(&mut self, report: &glib::Variant) -> Result<bool, ResizeReportError> {
        let (connector, size) = resize_report(report)?;
        if !self.sizes.remember(connector, size) {
            return Ok(false);
        }
        self.sizes_file
            .save(&self.sizes)
            .map_err(ResizeReportError::Save)?;
        Ok(true)
    }
}

fn milliseconds(duration: Duration) -> u32 {
    u32::try_from(duration.as_millis()).unwrap_or(u32::MAX)
}

#[derive(Debug, Error)]
pub enum ResizeReportError {
    #[error("a resize report is a dictionary of `connector`, `width`, and `height`")]
    Malformed,
    #[error("the resize report's connector is invalid")]
    Connector,
    #[error("the resize report's sizes are not numbers")]
    Size,
    #[error("remembering the size failed: {0:#}")]
    Save(anyhow::Error),
}

/// The monitor and size a `ResizedTo` call's `a{sv}` reports, held within the share bounds.
fn resize_report(
    report: &glib::Variant,
) -> Result<(MonitorConnector, QuakeSize), ResizeReportError> {
    if report.type_().as_str() != "a{sv}" {
        return Err(ResizeReportError::Malformed);
    }
    let dict = VariantDict::new(Some(report));
    let connector = dict
        .lookup::<String>("connector")
        .ok()
        .flatten()
        .ok_or(ResizeReportError::Malformed)?;
    let connector =
        MonitorConnector::try_new(connector).map_err(|_| ResizeReportError::Connector)?;
    let share = |key| {
        dict.lookup::<f64>(key)
            .ok()
            .flatten()
            .and_then(WorkAreaFraction::clamped_from_ratio)
            .ok_or(ResizeReportError::Size)
    };
    Ok((
        connector,
        QuakeSize {
            width: share("width")?,
            height: share("height")?,
        },
    ))
}

/// Why the extension showed the quake, as a `Summoned` call reports it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SummonReason {
    /// The toggle chord or a `Toggle` call.
    Toggle,
    /// A launch or the quake itself asked to show it.
    Request,
    /// The waiting-agent chord, which lands on the agent that has waited longest.
    WaitingAgent,
}

impl SummonReason {
    /// The reason a `Summoned` call's `a{sv}` names; an unknown or missing reason is a request.
    #[must_use]
    pub fn from_variant(details: &glib::Variant) -> Self {
        let reason = (details.type_().as_str() == "a{sv}")
            .then(|| VariantDict::new(Some(details)))
            .and_then(|dict| dict.lookup::<String>("reason").ok().flatten());
        match reason.as_deref() {
            Some("toggle") => Self::Toggle,
            Some("waiting-agent") => Self::WaitingAgent,
            _ => Self::Request,
        }
    }
}

/// `gui/<port>/quake-sizes.json`, the sizes the user resized the quake to per monitor.
struct QuakeSizesFile {
    file: PortStateFile<SavedQuakeSizes>,
}

impl QuakeSizesFile {
    fn new(configuration: &Path, port: ConfiguredServerPort) -> Self {
        Self {
            file: PortStateFile::new(configuration, port, "quake-sizes.json"),
        }
    }

    /// The remembered sizes, skipping entries that are no longer valid; a missing file
    /// remembers none.
    fn load(&self) -> anyhow::Result<QuakeSizeMemory> {
        let saved = self.file.load_or_default()?;
        Ok(QuakeSizeMemory::from_entries(
            saved.monitors.into_iter().filter_map(|saved| {
                Some((
                    MonitorConnector::try_new(saved.connector).ok()?,
                    QuakeSize {
                        width: WorkAreaFraction::try_from_permille(saved.width_permille).ok()?,
                        height: WorkAreaFraction::try_from_permille(saved.height_permille).ok()?,
                    },
                ))
            }),
        ))
    }

    fn save(&self, sizes: &QuakeSizeMemory) -> anyhow::Result<()> {
        let saved = SavedQuakeSizes {
            monitors: sizes
                .iter()
                .map(|(connector, size)| SavedQuakeSize {
                    connector: connector.as_str().to_owned(),
                    width_permille: size.width.permille(),
                    height_permille: size.height.permille(),
                })
                .collect(),
        };
        self.file.save(&saved)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use mimux_models::quake::placement::{QuakeEdge, QuakeMonitorPolicy};

    use super::*;

    fn port() -> ConfiguredServerPort {
        ConfiguredServerPort::try_new(7681).unwrap()
    }

    fn report(text: &str) -> glib::Variant {
        glib::Variant::parse(None, text).unwrap()
    }

    #[test]
    fn the_placement_carries_the_configuration_timings_and_remembered_sizes() {
        let directory = tempfile::tempdir().unwrap();
        let configuration = directory.path().join("config.toml");
        let placement = QuakePlacement {
            edge: QuakeEdge::Left,
            monitor: QuakeMonitorPolicy::Pointer,
            autohide: true,
            ..QuakePlacement::default()
        };
        let (mut dock, failure) = QuakeDock::load(&configuration, port(), placement);
        assert!(failure.is_none());
        assert!(
            dock.resized_to(&report(
                "{'connector': <'DP-1'>, 'width': <0.5>, 'height': <0.02>}"
            ))
            .unwrap()
        );
        let variant = dock.placement_variant();
        assert_eq!(variant.type_().as_str(), "a{sv}");
        let dict = VariantDict::new(Some(&variant));
        assert_eq!(
            dict.lookup::<String>("edge").unwrap().as_deref(),
            Some("left")
        );
        assert_eq!(dict.lookup::<f64>("width").unwrap(), Some(0.4));
        assert_eq!(dict.lookup::<f64>("height").unwrap(), Some(1.0));
        assert_eq!(
            dict.lookup::<String>("monitor").unwrap().as_deref(),
            Some("pointer")
        );
        assert_eq!(dict.lookup::<bool>("autohide").unwrap(), Some(true));
        assert_eq!(dict.lookup::<u32>("slide-in-ms").unwrap(), Some(180));
        let sizes = dict
            .lookup::<std::collections::HashMap<String, (f64, f64)>>("sizes")
            .unwrap()
            .unwrap();
        assert_eq!(sizes.get("DP-1"), Some(&(0.5, 0.1)), "held to a tenth");

        let (reloaded, failure) = QuakeDock::load(&configuration, port(), placement);
        assert!(failure.is_none());
        assert_eq!(reloaded.sizes, dock.sizes, "the sizes survive a relaunch");
    }

    #[test]
    fn a_repeated_resize_writes_nothing_and_malformed_reports_are_refused() {
        let directory = tempfile::tempdir().unwrap();
        let configuration = directory.path().join("config.toml");
        let (mut dock, _) = QuakeDock::load(&configuration, port(), QuakePlacement::default());
        let resize = report("{'connector': <'eDP-1'>, 'width': <0.45>, 'height': <1.0>}");
        assert!(dock.resized_to(&resize).unwrap());
        assert!(!dock.resized_to(&resize).unwrap());
        for malformed in [
            "{'width': <0.5>, 'height': <1.0>}",
            "('eDP-1', 0.5, 1.0)",
            "{'connector': <'eDP 1'>, 'width': <0.5>, 'height': <1.0>}",
            "{'connector': <'eDP-1'>, 'width': <'half'>, 'height': <1.0>}",
        ] {
            assert!(dock.resized_to(&report(malformed)).is_err(), "{malformed}");
        }
    }

    #[test]
    fn an_unreadable_sizes_file_leaves_no_size_remembered_and_says_why() {
        let directory = tempfile::tempdir().unwrap();
        let configuration = directory.path().join("config.toml");
        let sizes_file = QuakeSizesFile::new(&configuration, port());
        let path = sizes_file.file.path();
        assert_eq!(path, directory.path().join("gui/7681/quake-sizes.json"));
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "{\"monitors\": 3}").unwrap();
        let (dock, failure) = QuakeDock::load(&configuration, port(), QuakePlacement::default());
        assert!(failure.is_some());
        assert_eq!(dock.sizes, QuakeSizeMemory::default());

        fs::write(
            path,
            r#"{"monitors": [{"connector": "DP-1", "width_permille": 50, "height_permille": 1000},
                {"connector": "DP-2", "width_permille": 300, "height_permille": 1000}]}"#,
        )
        .unwrap();
        let (dock, failure) = QuakeDock::load(&configuration, port(), QuakePlacement::default());
        assert!(failure.is_none());
        let connectors: Vec<_> = dock
            .sizes
            .iter()
            .map(|(connector, _)| connector.as_str())
            .collect();
        assert_eq!(connectors, ["DP-2"], "an out-of-bounds entry is skipped");
    }

    #[test]
    fn summon_reasons_default_to_a_request() {
        assert_eq!(
            SummonReason::from_variant(&report("{'reason': <'waiting-agent'>}")),
            SummonReason::WaitingAgent
        );
        assert_eq!(
            SummonReason::from_variant(&report("{'reason': <'toggle'>}")),
            SummonReason::Toggle
        );
        assert_eq!(
            SummonReason::from_variant(&report("{'reason': <'later'>}")),
            SummonReason::Request
        );
        assert_eq!(
            SummonReason::from_variant(&report("@a{sv} {}")),
            SummonReason::Request
        );
    }
}
