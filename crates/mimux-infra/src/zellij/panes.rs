//! Selects the pane a zellij session presents from its tab and pane listings.

use std::path::PathBuf;

use serde::{Deserialize, Deserializer};

/// Distinguishes the tiled layout from the floating panes drawn above it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum PaneLayer {
    Tiled,
    Floating,
}

fn floating_layer<'de, D: Deserializer<'de>>(deserializer: D) -> Result<PaneLayer, D::Error> {
    Ok(if bool::deserialize(deserializer)? {
        PaneLayer::Floating
    } else {
        PaneLayer::Tiled
    })
}

/// One entry of `zellij action list-tabs --json`.
#[derive(Debug, Deserialize)]
pub(super) struct ZellijTab {
    position: usize,
    active: bool,
    /// The layer that holds focus: floating panes take it while they are visible.
    #[serde(
        rename = "are_floating_panes_visible",
        deserialize_with = "floating_layer"
    )]
    focused_layer: PaneLayer,
}

/// One entry of `zellij action list-panes --json --all`.
#[derive(Debug, Deserialize)]
pub(super) struct ZellijPane {
    is_plugin: bool,
    is_focused: bool,
    exited: bool,
    #[serde(rename = "is_floating", deserialize_with = "floating_layer")]
    layer: PaneLayer,
    tab_position: usize,
    pane_cwd: Option<PathBuf>,
}

/// Returns the working directory of the focused terminal pane in the first active tab.
///
/// Every tab keeps a focused pane in each layer, so the active tab and its focused layer decide
/// which one a client sees.
pub(super) fn active_pane_working_directory(
    tabs: &[ZellijTab],
    panes: &[ZellijPane],
) -> Option<PathBuf> {
    let tab = tabs
        .iter()
        .filter(|tab| tab.active)
        .min_by_key(|tab| tab.position)?;
    panes
        .iter()
        .filter(|pane| {
            pane.tab_position == tab.position && pane.is_focused && pane.layer == tab.focused_layer
        })
        .find(|pane| !pane.is_plugin && !pane.exited)?
        .pane_cwd
        .clone()
        .filter(|directory| directory.is_absolute())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn tab(position: usize, active: bool, focused_layer: PaneLayer) -> ZellijTab {
        ZellijTab {
            position,
            active,
            focused_layer,
        }
    }

    fn terminal(tab_position: usize, is_focused: bool, layer: PaneLayer, cwd: &str) -> ZellijPane {
        ZellijPane {
            is_plugin: false,
            is_focused,
            exited: false,
            layer,
            tab_position,
            pane_cwd: Some(PathBuf::from(cwd)),
        }
    }

    #[test]
    fn listings_decode_from_zellij_json_with_unknown_fields() {
        let tabs: Vec<ZellijTab> = serde_json::from_str(
            r#"[{"position":0,"name":"Tab #1","active":true,"are_floating_panes_visible":false,"tab_id":0}]"#,
        )
        .unwrap();
        let panes: Vec<ZellijPane> = serde_json::from_str(
            r#"[
                {"id":1,"is_plugin":true,"is_focused":false,"is_floating":false,"exited":false,"tab_position":0,"plugin_url":"tab-bar"},
                {"id":0,"is_plugin":false,"is_focused":true,"is_floating":false,"exited":false,"tab_position":0,"pane_cwd":"/projects/mux","pane_command":"/usr/bin/zsh"}
            ]"#,
        )
        .unwrap();

        assert_eq!(
            active_pane_working_directory(&tabs, &panes),
            Some(PathBuf::from("/projects/mux"))
        );
    }

    #[test]
    fn the_active_tab_selects_among_per_tab_focused_panes() {
        let panes = [
            terminal(0, true, PaneLayer::Tiled, "/first"),
            terminal(1, true, PaneLayer::Tiled, "/second"),
        ];

        assert_eq!(
            active_pane_working_directory(
                &[
                    tab(0, false, PaneLayer::Tiled),
                    tab(1, true, PaneLayer::Tiled)
                ],
                &panes
            ),
            Some(PathBuf::from("/second"))
        );
        assert_eq!(
            active_pane_working_directory(
                &[
                    tab(0, false, PaneLayer::Tiled),
                    tab(1, false, PaneLayer::Tiled)
                ],
                &panes
            ),
            None
        );
    }

    #[test]
    fn visible_floating_panes_take_focus_over_the_tiled_layout() {
        let panes = [
            terminal(0, true, PaneLayer::Tiled, "/tiled"),
            terminal(0, true, PaneLayer::Floating, "/floating"),
        ];

        assert_eq!(
            active_pane_working_directory(&[tab(0, true, PaneLayer::Floating)], &panes),
            Some(PathBuf::from("/floating"))
        );
        assert_eq!(
            active_pane_working_directory(&[tab(0, true, PaneLayer::Tiled)], &panes),
            Some(PathBuf::from("/tiled"))
        );
    }

    #[test]
    fn focused_plugins_exited_panes_and_relative_directories_are_unavailable() {
        let mut plugin = terminal(0, true, PaneLayer::Tiled, "/plugin");
        plugin.is_plugin = true;
        let mut exited = terminal(0, true, PaneLayer::Tiled, "/exited");
        exited.exited = true;
        let tabs = [tab(0, true, PaneLayer::Tiled)];

        assert_eq!(active_pane_working_directory(&tabs, &[plugin]), None);
        assert_eq!(active_pane_working_directory(&tabs, &[exited]), None);
        assert_eq!(
            active_pane_working_directory(
                &tabs,
                &[terminal(0, true, PaneLayer::Tiled, "relative")]
            ),
            None
        );
    }
}
