//! Pure config-mutation helpers behind the Tab Profiles settings screen: add
//! a profile, delete one, drop a tab from one. No web APIs, so these unit-test
//! on the host (mirrors `terminal/tabs.rs`) — the component only wires them to
//! `TabProfilesCtx::replace`.

use wire::{TabProfile, TabProfilesConfig};

/// Why a name was refused by [`add_profile`], so the UI can say which.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AddProfileError {
    /// The trimmed name was empty.
    Blank,
    /// A profile with this (trimmed) name already exists.
    Duplicate(String),
}

/// Appends a new profile named `name` (trimmed) with an empty tab list.
///
/// # Errors
///
/// [`AddProfileError::Blank`] if the trimmed name is empty;
/// [`AddProfileError::Duplicate`] if it already names a profile. On error the
/// config is left unchanged.
pub fn add_profile(config: &mut TabProfilesConfig, name: &str) -> Result<(), AddProfileError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(AddProfileError::Blank);
    }
    if config.profiles.iter().any(|p| p.name == name) {
        return Err(AddProfileError::Duplicate(name.to_string()));
    }
    config.profiles.push(TabProfile {
        name: name.to_string(),
        tabs: Vec::new(),
    });
    Ok(())
}

/// Removes the profile named `name`, clearing `active_profile` if it pointed
/// at the deleted profile. No-op if no profile by that name exists.
pub fn delete_profile(config: &mut TabProfilesConfig, name: &str) {
    config.profiles.retain(|p| p.name != name);
    if config.active_profile.as_deref() == Some(name) {
        config.active_profile = None;
    }
}

/// Removes `tab` from the profile named `profile`'s tab list. No-op if either
/// is absent.
pub fn remove_tab_from_profile(config: &mut TabProfilesConfig, profile: &str, tab: &str) {
    if let Some(p) = config.profiles.iter_mut().find(|p| p.name == profile) {
        p.tabs.retain(|t| t != tab);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabMove {
    Up,
    Down,
}

/// Moves `tab` one slot inside `profile`'s tab list. Returns whether the list changed.
pub fn move_tab_in_profile(
    config: &mut TabProfilesConfig,
    profile: &str,
    tab: &str,
    direction: TabMove,
) -> bool {
    let Some(p) = config.profiles.iter_mut().find(|p| p.name == profile) else {
        return false;
    };
    let Some(idx) = p.tabs.iter().position(|t| t == tab) else {
        return false;
    };
    let target = match direction {
        TabMove::Up if idx > 0 => idx - 1,
        TabMove::Down if idx + 1 < p.tabs.len() => idx + 1,
        _ => return false,
    };
    p.tabs.swap(idx, target);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg_with_work_profile() -> TabProfilesConfig {
        TabProfilesConfig {
            active_profile: Some("work".into()),
            profiles: vec![TabProfile {
                name: "work".into(),
                tabs: vec!["proj-a".into()],
            }],
        }
    }

    #[test]
    fn add_profile_appends_a_new_profile() {
        let mut cfg = cfg_with_work_profile();
        assert_eq!(add_profile(&mut cfg, "personal"), Ok(()));
        assert_eq!(cfg.profiles[1].name, "personal");
        assert!(cfg.profiles[1].tabs.is_empty());
    }

    #[test]
    fn add_profile_trims_surrounding_whitespace() {
        let mut cfg = TabProfilesConfig::default();
        assert_eq!(add_profile(&mut cfg, "  personal  "), Ok(()));
        assert_eq!(cfg.profiles[0].name, "personal");
    }

    #[test]
    fn add_profile_rejects_a_blank_name() {
        let mut cfg = TabProfilesConfig::default();
        assert_eq!(add_profile(&mut cfg, "   "), Err(AddProfileError::Blank));
        assert!(cfg.profiles.is_empty());
    }

    #[test]
    fn add_profile_rejects_a_duplicate_name_after_trimming() {
        let mut cfg = cfg_with_work_profile();
        assert_eq!(
            add_profile(&mut cfg, " work "),
            Err(AddProfileError::Duplicate("work".into()))
        );
        assert_eq!(cfg.profiles.len(), 1);
    }

    #[test]
    fn delete_profile_removes_it_and_clears_active_if_it_was_active() {
        let mut cfg = cfg_with_work_profile();
        delete_profile(&mut cfg, "work");
        assert!(cfg.profiles.is_empty());
        assert_eq!(cfg.active_profile, None);
    }

    #[test]
    fn delete_profile_leaves_active_alone_when_a_different_profile_is_deleted() {
        let mut cfg = cfg_with_work_profile();
        cfg.profiles.push(TabProfile {
            name: "personal".into(),
            tabs: vec![],
        });
        delete_profile(&mut cfg, "personal");
        assert_eq!(cfg.profiles.len(), 1);
        assert_eq!(cfg.active_profile.as_deref(), Some("work"));
    }

    #[test]
    fn remove_tab_from_profile_drops_the_named_tab() {
        let mut cfg = cfg_with_work_profile();
        remove_tab_from_profile(&mut cfg, "work", "proj-a");
        assert!(cfg.profiles[0].tabs.is_empty());
    }

    #[test]
    fn remove_tab_from_profile_is_a_noop_for_an_unknown_profile_or_tab() {
        let mut cfg = cfg_with_work_profile();
        remove_tab_from_profile(&mut cfg, "ghost", "proj-a");
        remove_tab_from_profile(&mut cfg, "work", "ghost-tab");
        assert_eq!(cfg.profiles[0].tabs, vec!["proj-a".to_string()]);
    }

    #[test]
    fn move_tab_reorders_within_one_profile() {
        let mut cfg = cfg_with_work_profile();
        cfg.profiles[0].tabs.push("proj-b".into());
        cfg.profiles[0].tabs.push("proj-c".into());

        move_tab_in_profile(&mut cfg, "work", "proj-b", TabMove::Up);
        assert_eq!(cfg.profiles[0].tabs, vec!["proj-b", "proj-a", "proj-c"]);

        move_tab_in_profile(&mut cfg, "work", "proj-b", TabMove::Down);
        assert_eq!(cfg.profiles[0].tabs, vec!["proj-a", "proj-b", "proj-c"]);
    }

    #[test]
    fn move_tab_is_noop_at_edges_or_when_missing() {
        let mut cfg = cfg_with_work_profile();
        cfg.profiles[0].tabs.push("proj-b".into());

        move_tab_in_profile(&mut cfg, "work", "proj-a", TabMove::Up);
        move_tab_in_profile(&mut cfg, "work", "proj-b", TabMove::Down);
        move_tab_in_profile(&mut cfg, "work", "ghost-tab", TabMove::Up);
        move_tab_in_profile(&mut cfg, "ghost", "proj-a", TabMove::Down);

        assert_eq!(cfg.profiles[0].tabs, vec!["proj-a", "proj-b"]);
    }
}
