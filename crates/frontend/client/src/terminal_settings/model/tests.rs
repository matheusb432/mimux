use super::*;

#[test]
fn font_size_accepts_bounds_and_default() {
    assert_eq!(TerminalFontSize::new(10).unwrap().as_px(), 10);
    assert_eq!(TerminalFontSize::DEFAULT.as_px(), 13);
    assert_eq!(TerminalFontSize::new(20).unwrap().as_px(), 20);
}

#[test]
fn font_size_rejects_out_of_range() {
    assert_eq!(
        TerminalFontSize::new(9).unwrap_err(),
        TerminalSettingsIssue::FontSizeOutOfRange {
            raw: "9".into(),
            min: 10,
            max: 20,
        }
    );
    assert_eq!(
        TerminalFontSize::new(21).unwrap_err(),
        TerminalSettingsIssue::FontSizeOutOfRange {
            raw: "21".into(),
            min: 10,
            max: 20,
        }
    );
}

#[test]
fn malformed_font_size_repairs_to_default() {
    let load = load_terminal_settings(
        "huge",
        ShortcutOrder::DEFAULT_STORAGE,
        ScrollRoller::DEFAULT_STORAGE,
        "",
    );
    let TerminalSettingsLoad::Repaired { settings, issues } = load else {
        panic!("malformed font size should repair");
    };
    assert_eq!(settings.font_size(), TerminalFontSize::DEFAULT);
    assert_eq!(
        issues,
        vec![TerminalSettingsIssue::InvalidFontSize { raw: "huge".into() }]
    );
}

#[test]
fn out_of_range_font_size_repairs_by_clamping() {
    let load = load_terminal_settings(
        "42",
        ShortcutOrder::DEFAULT_STORAGE,
        ScrollRoller::DEFAULT_STORAGE,
        "",
    );
    let TerminalSettingsLoad::Repaired { settings, issues } = load else {
        panic!("out-of-range font size should repair");
    };
    assert_eq!(settings.font_size().as_px(), 20);
    assert_eq!(
        issues,
        vec![TerminalSettingsIssue::FontSizeOutOfRange {
            raw: "42".into(),
            min: 10,
            max: 20,
        }]
    );
}

#[test]
fn wide_numeric_font_size_repairs_by_clamping() {
    let high = load_terminal_settings(
        "999",
        ShortcutOrder::DEFAULT_STORAGE,
        ScrollRoller::DEFAULT_STORAGE,
        "",
    );
    let TerminalSettingsLoad::Repaired {
        settings: high_settings,
        issues: high_issues,
    } = high
    else {
        panic!("wide high font size should repair");
    };
    assert_eq!(high_settings.font_size(), TerminalFontSize::MAX);
    assert_eq!(
        high_issues,
        vec![TerminalSettingsIssue::FontSizeOutOfRange {
            raw: "999".into(),
            min: 10,
            max: 20,
        }]
    );

    let very_high = load_terminal_settings(
        "999999",
        ShortcutOrder::DEFAULT_STORAGE,
        ScrollRoller::DEFAULT_STORAGE,
        "",
    );
    let TerminalSettingsLoad::Repaired {
        settings: very_high_settings,
        issues: very_high_issues,
    } = very_high
    else {
        panic!("very high font size should repair");
    };
    assert_eq!(very_high_settings.font_size(), TerminalFontSize::MAX);
    assert_eq!(
        very_high_issues,
        vec![TerminalSettingsIssue::FontSizeOutOfRange {
            raw: "999999".into(),
            min: 10,
            max: 20,
        }]
    );

    let low = load_terminal_settings(
        "-1",
        ShortcutOrder::DEFAULT_STORAGE,
        ScrollRoller::DEFAULT_STORAGE,
        "",
    );
    let TerminalSettingsLoad::Repaired {
        settings: low_settings,
        issues: low_issues,
    } = low
    else {
        panic!("negative font size should repair");
    };
    assert_eq!(low_settings.font_size(), TerminalFontSize::MIN);
    assert_eq!(
        low_issues,
        vec![TerminalSettingsIssue::FontSizeOutOfRange {
            raw: "-1".into(),
            min: 10,
            max: 20,
        }]
    );
}

#[test]
fn repaired_settings_have_canonical_storage_values() {
    let TerminalSettingsLoad::Repaired { settings, .. } =
        load_terminal_settings("oops", "esc,esc", ScrollRoller::DEFAULT_STORAGE, "")
    else {
        panic!("bad storage should repair");
    };
    assert_eq!(settings.font_size().to_storage(), "13");
    assert_eq!(
        settings.shortcuts().to_storage(),
        "esc,!tab,!ctrl,!alt,!interrupt,!backspace,!left,!up,!down,!right,!home,!end"
    );
}

#[test]
fn font_size_step_clamps_to_supported_range() {
    assert_eq!(TerminalFontSize::MIN.step(-1), TerminalFontSize::MIN);
    assert_eq!(TerminalFontSize::DEFAULT.step(1).as_px(), 14);
    assert_eq!(TerminalFontSize::MAX.step(1), TerminalFontSize::MAX);
}

#[test]
fn default_shortcut_storage_loads_all_enabled_in_order() {
    let TerminalShortcutLoad::Valid(order) =
        ShortcutOrder::from_storage(ShortcutOrder::DEFAULT_STORAGE)
    else {
        panic!("default shortcut storage should be valid");
    };
    let ids: Vec<_> = order.slots().iter().map(|slot| slot.id()).collect();
    assert_eq!(ids, ShortcutId::ALL);
    assert!(order.slots().iter().all(|slot| slot.enabled()));
    assert_eq!(order.to_storage(), ShortcutOrder::DEFAULT_STORAGE);
    assert!(ShortcutOrder::DEFAULT_STORAGE.ends_with("home,end"));
}

#[test]
fn empty_shortcut_storage_repairs_to_default() {
    let load = ShortcutOrder::from_storage("");
    let TerminalShortcutLoad::Repaired { order, issues } = load else {
        panic!("empty shortcut storage should repair");
    };
    assert_eq!(order.to_storage(), ShortcutOrder::DEFAULT_STORAGE);
    assert_eq!(issues, vec![TerminalSettingsIssue::EmptyShortcutStorage]);
}

#[test]
fn old_page_shortcut_storage_migrates_to_home_and_end() {
    // Pre-backspace storage: page ids rename silently; the missing backspace is
    // restored disabled at the end and reported for repair persistence.
    let load = ShortcutOrder::from_storage(
        "esc,tab,ctrl,alt,interrupt,left,up,down,right,page_up,page_down",
    );
    let TerminalShortcutLoad::Repaired { order, issues } = load else {
        panic!("pre-backspace shortcut storage should repair");
    };

    assert_eq!(
        issues,
        vec![TerminalSettingsIssue::MissingShortcut {
            id: ShortcutId::Backspace
        }]
    );
    assert_eq!(
        order.to_storage(),
        "esc,tab,ctrl,alt,interrupt,left,up,down,right,home,end,!backspace"
    );
}

#[test]
fn shortcut_storage_reports_unknown_duplicate_and_missing() {
    let load = ShortcutOrder::from_storage("esc,esc,nope,!tab");
    let TerminalShortcutLoad::Repaired { order, issues } = load else {
        panic!("unexpected shortcut storage should repair");
    };
    assert_eq!(
        issues,
        vec![
            TerminalSettingsIssue::DuplicateShortcut {
                id: ShortcutId::Esc
            },
            TerminalSettingsIssue::UnknownShortcut { raw: "nope".into() },
            TerminalSettingsIssue::MissingShortcut {
                id: ShortcutId::Ctrl
            },
            TerminalSettingsIssue::MissingShortcut {
                id: ShortcutId::Alt
            },
            TerminalSettingsIssue::MissingShortcut {
                id: ShortcutId::Interrupt,
            },
            TerminalSettingsIssue::MissingShortcut {
                id: ShortcutId::Backspace,
            },
            TerminalSettingsIssue::MissingShortcut {
                id: ShortcutId::Left
            },
            TerminalSettingsIssue::MissingShortcut { id: ShortcutId::Up },
            TerminalSettingsIssue::MissingShortcut {
                id: ShortcutId::Down
            },
            TerminalSettingsIssue::MissingShortcut {
                id: ShortcutId::Right
            },
            TerminalSettingsIssue::MissingShortcut {
                id: ShortcutId::Home
            },
            TerminalSettingsIssue::MissingShortcut {
                id: ShortcutId::End,
            },
        ]
    );
    assert_eq!(order.slots()[0].id(), ShortcutId::Esc);
    assert!(order.slots()[0].enabled());
    assert_eq!(order.slots()[1].id(), ShortcutId::Tab);
    assert!(!order.slots()[1].enabled());
}

#[test]
fn toggle_preserves_order_and_changes_only_state() {
    let order = ShortcutOrder::default();
    let next = order.toggle(ShortcutId::Esc);
    assert_eq!(next.slots()[0].id(), ShortcutId::Esc);
    assert!(!next.slots()[0].enabled());
    assert_eq!(next.slots()[1].id(), ShortcutId::Tab);
    assert!(next.slots()[1].enabled());
    assert!(next.to_storage().starts_with("!esc,tab"));
}

#[test]
fn move_slot_swaps_with_neighbor_and_reports_boundaries() {
    let order = ShortcutOrder::default();
    let moved = order
        .move_slot(ShortcutId::Tab, ShortcutMove::Up)
        .expect("tab can move up");
    assert_eq!(moved.slots()[0].id(), ShortcutId::Tab);
    assert_eq!(moved.slots()[1].id(), ShortcutId::Esc);
    assert_eq!(
        moved
            .move_slot(ShortcutId::Tab, ShortcutMove::Up)
            .unwrap_err(),
        TerminalSettingsIssue::MoveUnavailable {
            id: ShortcutId::Tab,
            direction: ShortcutMove::Up,
        }
    );
}

#[test]
fn shortcut_order_reports_available_moves() {
    let order = ShortcutOrder::default();

    assert!(!order.can_move(ShortcutId::Esc, ShortcutMove::Up));
    assert!(order.can_move(ShortcutId::Esc, ShortcutMove::Down));
    assert!(order.can_move(ShortcutId::Tab, ShortcutMove::Up));
    assert!(order.can_move(ShortcutId::Tab, ShortcutMove::Down));
    assert!(order.can_move(ShortcutId::End, ShortcutMove::Up));
    assert!(!order.can_move(ShortcutId::End, ShortcutMove::Down));
}

#[test]
fn enabled_shortcuts_preserve_configured_order() {
    let TerminalShortcutLoad::Valid(order) = ShortcutOrder::from_storage(
        "tab,!esc,ctrl,!alt,interrupt,backspace,left,up,down,right,home,end",
    ) else {
        panic!("complete shortcut storage should stay valid");
    };
    let enabled: Vec<_> = order.enabled().map(ShortcutSlot::id).collect();

    assert_eq!(
        enabled,
        vec![
            ShortcutId::Tab,
            ShortcutId::Ctrl,
            ShortcutId::Interrupt,
            ShortcutId::Backspace,
            ShortcutId::Left,
            ShortcutId::Up,
            ShortcutId::Down,
            ShortcutId::Right,
            ShortcutId::Home,
            ShortcutId::End,
        ]
    );
}

#[test]
fn shortcut_id_display_uses_storage_id() {
    assert_eq!(ShortcutId::End.to_string(), "end");
    assert_eq!(ShortcutId::Interrupt.to_string(), "interrupt");
}

#[test]
fn shortcut_enabled_state_is_looked_up_by_id() {
    let TerminalShortcutLoad::Valid(order) = ShortcutOrder::from_storage(
        "tab,!esc,ctrl,!alt,interrupt,backspace,left,up,down,right,home,end",
    ) else {
        panic!("complete shortcut storage should stay valid");
    };

    assert_eq!(order.is_enabled(ShortcutId::Esc), Some(false));
    assert_eq!(order.is_enabled(ShortcutId::Tab), Some(true));
}

#[test]
fn scroll_roller_defaults_enabled_and_round_trips() {
    assert!(ScrollRoller::DEFAULT.is_enabled());
    assert_eq!(ScrollRoller::repair("on").0, ScrollRoller::Enabled);
    assert_eq!(ScrollRoller::repair("off").0, ScrollRoller::Disabled);
    assert_eq!(ScrollRoller::Enabled.to_storage(), "on");
    assert_eq!(ScrollRoller::Disabled.to_storage(), "off");
    assert!(ScrollRoller::repair("on").1.is_none());
}

#[test]
fn empty_roller_storage_is_default_without_issue() {
    let (roller, issue) = ScrollRoller::repair("");
    assert_eq!(roller, ScrollRoller::DEFAULT);
    assert!(issue.is_none());
}

#[test]
fn malformed_roller_storage_repairs_to_default_with_issue() {
    let (roller, issue) = ScrollRoller::repair("maybe");
    assert_eq!(roller, ScrollRoller::DEFAULT);
    assert_eq!(
        issue,
        Some(TerminalSettingsIssue::InvalidScrollRoller {
            raw: "maybe".into()
        })
    );
}

#[test]
fn load_threads_roller_and_reports_invalid() {
    let load = load_terminal_settings("13", ShortcutOrder::DEFAULT_STORAGE, "nope", "");
    let TerminalSettingsLoad::Repaired { settings, issues } = load else {
        panic!("bad roller storage should repair");
    };
    assert_eq!(settings.scroll_roller(), ScrollRoller::Enabled);
    assert!(issues.contains(&TerminalSettingsIssue::InvalidScrollRoller { raw: "nope".into() }));
}

#[test]
fn terminal_theme_all_has_six_unique_ids_default_first() {
    let ids: Vec<_> = TerminalTheme::ALL.iter().map(|t| t.id()).collect();
    assert_eq!(ids.len(), 6);
    assert_eq!(TerminalTheme::ALL[0], TerminalTheme::Default);
    let mut sorted = ids.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted.len(), 6, "ids must be unique");
}

#[test]
fn terminal_theme_repair_maps_empty_and_known_and_unknown() {
    assert_eq!(TerminalTheme::repair("").0, TerminalTheme::Default);
    assert!(TerminalTheme::repair("").1.is_none());
    assert_eq!(
        TerminalTheme::repair("ayu-mirage").0,
        TerminalTheme::AyuMirage
    );
    assert!(TerminalTheme::repair("ayu-mirage").1.is_none());
    let (repaired, issue) = TerminalTheme::repair("bogus");
    assert_eq!(repaired, TerminalTheme::Default);
    assert!(matches!(
        issue,
        Some(TerminalSettingsIssue::UnknownTerminalTheme { .. })
    ));
}

#[test]
fn terminal_theme_to_storage_roundtrips_through_repair() {
    for theme in TerminalTheme::ALL {
        assert_eq!(TerminalTheme::repair(&theme.to_storage()).0, theme);
    }
}

#[test]
fn terminal_theme_tags_are_sensible() {
    assert_eq!(TerminalTheme::Default.tag(), TerminalThemeTag::FollowsShell);
    assert_eq!(TerminalTheme::AyuLight.tag(), TerminalThemeTag::Light);
    assert_eq!(TerminalTheme::AyuMirage.tag(), TerminalThemeTag::Dark);
}
