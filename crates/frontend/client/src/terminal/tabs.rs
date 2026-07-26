//! Pure terminal-tab ordering, visibility, and focus selection.
//!
//! The active route mounts one terminal connection; inactive tabs are identities only.

/// Appends a missing tab without changing existing order.
///
/// Returns whether the tab was inserted.
pub fn open_tab(tabs: &mut Vec<String>, name: &str) -> bool {
    if tabs.iter().any(|t| t == name) {
        return false;
    }
    tabs.push(name.to_string());
    true
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VisibleTab {
    pub name: String,
    pub is_open: bool,
}

impl VisibleTab {
    pub fn open(name: &str) -> Self {
        Self {
            name: name.to_string(),
            is_open: true,
        }
    }

    pub fn pinned(name: &str) -> Self {
        Self {
            name: name.to_string(),
            is_open: false,
        }
    }
}

/// Builds visible tabs in profile order, followed by open ad-hoc tabs.
pub fn visible_tabs(profile_tabs: Option<&[String]>, open: &[String]) -> Vec<VisibleTab> {
    let Some(profile_tabs) = profile_tabs else {
        return open.iter().map(|name| VisibleTab::open(name)).collect();
    };

    let mut visible = profile_tabs
        .iter()
        .map(|name| {
            if is_fixed_tab(open, name) {
                VisibleTab::open(name)
            } else {
                VisibleTab::pinned(name)
            }
        })
        .collect::<Vec<_>>();

    visible.extend(
        open.iter()
            .filter(|name| !is_fixed_tab(profile_tabs, name))
            .map(|name| VisibleTab::open(name)),
    );
    visible
}

/// Remove `name` from `tabs` (no-op if absent).
pub fn close_tab(tabs: &mut Vec<String>, name: &str) {
    tabs.retain(|t| t != name);
}

/// Selects the right neighbor after close, falling back to the left neighbor.
///
/// Returns `None` when the closing tab is absent or no tabs remain.
pub fn next_active(tabs: &[String], closing: &str) -> Option<String> {
    let idx = tabs.iter().position(|t| t == closing)?;
    let remaining = tabs.len() - 1;
    if remaining == 0 {
        return None;
    }
    // After removal, the right neighbor shifts into the closed tab's index.
    let next = idx.min(remaining - 1);
    tabs.iter()
        .enumerate()
        .filter(|(i, _)| *i != idx)
        .nth(next)
        .map(|(_, n)| n.clone())
}

/// Selects a neighboring tab with wraparound.
///
/// Returns `None` when the current tab is absent or no alternative exists.
pub fn step_session(tabs: &[String], current: &str, forward: bool) -> Option<String> {
    if tabs.len() < 2 {
        return None;
    }
    let idx = tabs.iter().position(|t| t == current)?;
    let n = tabs.len();
    let next = if forward {
        (idx + 1) % n
    } else {
        (idx + n - 1) % n
    };
    Some(tabs[next].clone())
}

/// Whether `name` belongs to the given profile's tab list.
pub fn is_fixed_tab(profile_tabs: &[String], name: &str) -> bool {
    profile_tabs.iter().any(|t| t == name)
}

/// A session-safe identity for an ad-hoc home-directory shell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdHocShellId(String);

impl AdHocShellId {
    /// Builds a `shell-<hex>` identity from random bits supplied by the caller.
    pub fn from_bits(bits: u64) -> Self {
        Self(format!("shell-{bits:016x}"))
    }

    pub fn into_name(self) -> String {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(names: &[&str]) -> Vec<String> {
        names.iter().map(std::string::ToString::to_string).collect()
    }

    #[test]
    fn open_tab_appends_when_absent() {
        let mut tabs = v(&["a"]);
        assert!(open_tab(&mut tabs, "b"));
        assert_eq!(tabs, v(&["a", "b"]));
    }

    #[test]
    fn open_tab_dedupes_existing() {
        let mut tabs = v(&["a", "b"]);
        assert!(!open_tab(&mut tabs, "a"));
        assert_eq!(tabs, v(&["a", "b"]));
    }

    #[test]
    fn close_tab_removes_named() {
        let mut tabs = v(&["a", "b", "c"]);
        close_tab(&mut tabs, "b");
        assert_eq!(tabs, v(&["a", "c"]));
    }

    #[test]
    fn close_tab_absent_is_noop() {
        let mut tabs = v(&["a"]);
        close_tab(&mut tabs, "z");
        assert_eq!(tabs, v(&["a"]));
    }

    #[test]
    fn next_active_picks_right_neighbor() {
        assert_eq!(next_active(&v(&["a", "b", "c"]), "b"), Some("c".into()));
        assert_eq!(next_active(&v(&["a", "b", "c"]), "a"), Some("b".into()));
    }

    #[test]
    fn next_active_falls_back_to_left_when_last() {
        assert_eq!(next_active(&v(&["a", "b", "c"]), "c"), Some("b".into()));
    }

    #[test]
    fn next_active_none_when_emptying() {
        assert_eq!(next_active(&v(&["a"]), "a"), None);
    }

    #[test]
    fn next_active_none_when_absent() {
        assert_eq!(next_active(&v(&["a", "b"]), "z"), None);
    }

    #[test]
    fn step_session_wraps_both_directions() {
        let t = v(&["a", "b", "c"]);
        assert_eq!(step_session(&t, "a", true), Some("b".into()));
        assert_eq!(step_session(&t, "c", true), Some("a".into())); // wrap forward
        assert_eq!(step_session(&t, "a", false), Some("c".into())); // wrap back
        assert_eq!(step_session(&t, "b", false), Some("a".into()));
    }

    #[test]
    fn step_session_none_when_trivial() {
        assert_eq!(step_session(&v(&["a"]), "a", true), None);
        assert_eq!(step_session(&v(&["a", "b"]), "z", true), None);
    }

    #[test]
    fn is_fixed_tab_true_only_when_present_in_the_profile_list() {
        assert!(is_fixed_tab(&v(&["a", "b"]), "a"));
        assert!(!is_fixed_tab(&v(&["a", "b"]), "z"));
        assert!(!is_fixed_tab(&v(&[]), "a"));
    }

    #[test]
    fn visible_tabs_keeps_profile_order_when_a_middle_tab_is_closed() {
        assert_eq!(
            visible_tabs(Some(&v(&["a", "b", "c"])), &v(&["a", "c"])),
            vec![
                VisibleTab::open("a"),
                VisibleTab::pinned("b"),
                VisibleTab::open("c")
            ]
        );
    }

    #[test]
    fn visible_tabs_appends_ad_hoc_open_tabs_after_profile_tabs() {
        assert_eq!(
            visible_tabs(Some(&v(&["a", "b"])), &v(&["scratch", "b", "a"])),
            vec![
                VisibleTab::open("a"),
                VisibleTab::open("b"),
                VisibleTab::open("scratch")
            ]
        );
    }

    #[test]
    fn visible_tabs_without_profile_matches_open_tabs() {
        assert_eq!(
            visible_tabs(None, &v(&["scratch", "logs"])),
            vec![VisibleTab::open("scratch"), VisibleTab::open("logs")]
        );
    }

    #[test]
    fn ad_hoc_shell_id_is_prefixed_hex_and_multiplexer_safe() {
        let id = AdHocShellId::from_bits(0x0a1b).into_name();
        assert_eq!(id, "shell-0000000000000a1b");
        assert!(id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'));
    }
}
