//! Pure terminal-tab ordering, visibility, and focus selection.
//!
//! The active route mounts one terminal connection; inactive tabs are identities only.

use mimux_models::SessionName;

/// Appends a missing tab without changing existing order.
///
/// Returns whether the tab was inserted.
pub(in crate::views::terminal) fn open_tab(
    tabs: &mut Vec<SessionName>,
    name: &SessionName,
) -> bool {
    if tabs.contains(name) {
        return false;
    }
    tabs.push(name.clone());
    true
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::views::terminal) struct VisibleTerminalTab {
    pub(in crate::views::terminal) name: SessionName,
    pub(in crate::views::terminal) is_open: bool,
}

impl VisibleTerminalTab {
    pub fn open(name: SessionName) -> Self {
        Self {
            name,
            is_open: true,
        }
    }

    pub fn pinned(name: SessionName) -> Self {
        Self {
            name,
            is_open: false,
        }
    }
}

/// Builds visible tabs in profile order, followed by open ad-hoc tabs.
pub(in crate::views::terminal) fn visible_tabs(
    profile_projects: Option<&[SessionName]>,
    open: &[SessionName],
) -> Vec<VisibleTerminalTab> {
    let Some(profile_projects) = profile_projects else {
        return open.iter().cloned().map(VisibleTerminalTab::open).collect();
    };

    let mut visible = profile_projects
        .iter()
        .map(|name| {
            if is_profile_project(open, name) {
                VisibleTerminalTab::open(name.clone())
            } else {
                VisibleTerminalTab::pinned(name.clone())
            }
        })
        .collect::<Vec<_>>();

    visible.extend(
        open.iter()
            .filter(|name| !is_profile_project(profile_projects, name))
            .cloned()
            .map(VisibleTerminalTab::open),
    );
    visible
}

/// Remove `name` from `tabs` (no-op if absent).
pub(in crate::views::terminal) fn close_tab(tabs: &mut Vec<SessionName>, name: &SessionName) {
    tabs.retain(|tab| tab != name);
}

/// Selects the right neighbor after close, falling back to the left neighbor.
///
/// Returns `None` when the closing tab is absent or no tabs remain.
pub(in crate::views::terminal) fn next_active(
    tabs: &[SessionName],
    closing: &SessionName,
) -> Option<SessionName> {
    let closing_index = tabs.iter().position(|tab| tab == closing)?;
    let remaining = tabs.len() - 1;
    if remaining == 0 {
        return None;
    }
    // After removal, the right neighbor shifts into the closed tab's index.
    let next_index = closing_index.min(remaining - 1);
    tabs.iter()
        .enumerate()
        .filter(|(index, _)| *index != closing_index)
        .nth(next_index)
        .map(|(_, name)| name.clone())
}

/// Selects a neighboring tab with wraparound.
///
/// Returns `None` when the current tab is absent or no alternative exists.
pub(in crate::views::terminal) fn step_session(
    tabs: &[SessionName],
    current: &SessionName,
    forward: bool,
) -> Option<SessionName> {
    if tabs.len() < 2 {
        return None;
    }
    let current_index = tabs.iter().position(|tab| tab == current)?;
    let tabs_len = tabs.len();
    let next_index = if forward {
        (current_index + 1) % tabs_len
    } else {
        (current_index + tabs_len - 1) % tabs_len
    };
    Some(tabs[next_index].clone())
}

/// Whether `name` belongs to the active profile's project list.
fn is_profile_project(profile_projects: &[SessionName], name: &SessionName) -> bool {
    profile_projects.contains(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(value: &str) -> SessionName {
        SessionName::try_new(value.to_string()).unwrap()
    }

    fn v(names: &[&str]) -> Vec<SessionName> {
        names.iter().map(|value| name(value)).collect()
    }

    #[test]
    fn open_and_close_tabs_preserve_unique_order() {
        let mut tabs = v(&["a"]);

        assert!(open_tab(&mut tabs, &name("b")));
        assert!(!open_tab(&mut tabs, &name("b")));
        close_tab(&mut tabs, &name("a"));

        assert_eq!(tabs, v(&["b"]));
    }

    #[test]
    fn next_active_prefers_right_then_left() {
        let tabs = v(&["a", "b", "c"]);

        assert_eq!(next_active(&tabs, &name("b")), Some(name("c")));
        assert_eq!(next_active(&tabs, &name("c")), Some(name("b")));
        assert_eq!(next_active(&v(&["a"]), &name("a")), None);
        assert_eq!(next_active(&tabs, &name("z")), None);
    }

    #[test]
    fn step_session_wraps_and_rejects_missing_or_solitary_sessions() {
        let t = v(&["a", "b", "c"]);

        assert_eq!(step_session(&t, &name("a"), true), Some(name("b")));
        assert_eq!(step_session(&t, &name("c"), true), Some(name("a")));
        assert_eq!(step_session(&t, &name("a"), false), Some(name("c")));
        assert_eq!(step_session(&v(&["a"]), &name("a"), true), None);
        assert_eq!(step_session(&t, &name("z"), true), None);
    }

    #[test]
    fn visible_tabs_keeps_profile_order_when_a_middle_tab_is_closed() {
        assert_eq!(
            visible_tabs(Some(&v(&["a", "b", "c"])), &v(&["a", "c"])),
            vec![
                VisibleTerminalTab::open(name("a")),
                VisibleTerminalTab::pinned(name("b")),
                VisibleTerminalTab::open(name("c"))
            ]
        );
    }

    #[test]
    fn visible_tabs_appends_ad_hoc_open_tabs_after_profile_projects() {
        assert_eq!(
            visible_tabs(Some(&v(&["a", "b"])), &v(&["scratch", "b", "a"])),
            vec![
                VisibleTerminalTab::open(name("a")),
                VisibleTerminalTab::open(name("b")),
                VisibleTerminalTab::open(name("scratch"))
            ]
        );
    }

    #[test]
    fn visible_tabs_without_profile_matches_open_tabs() {
        assert_eq!(
            visible_tabs(None, &v(&["scratch", "logs"])),
            vec![
                VisibleTerminalTab::open(name("scratch")),
                VisibleTerminalTab::open(name("logs"))
            ]
        );
    }
}
