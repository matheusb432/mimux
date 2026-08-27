use super::*;

#[test]
fn font_size_accepts_bounds_and_default() {
    assert_eq!(TerminalFontSize::new(10).unwrap().as_px(), 10);
    assert_eq!(TerminalFontSize::DEFAULT.as_px(), 11);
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
    let load = load_terminal_settings("huge", ShortcutOrder::DEFAULT_STORAGE, "", "");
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
    let load = load_terminal_settings("42", ShortcutOrder::DEFAULT_STORAGE, "", "");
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
    let high = load_terminal_settings("999", ShortcutOrder::DEFAULT_STORAGE, "", "");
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

    let very_high = load_terminal_settings("999999", ShortcutOrder::DEFAULT_STORAGE, "", "");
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

    let low = load_terminal_settings("-1", ShortcutOrder::DEFAULT_STORAGE, "", "");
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
        load_terminal_settings("oops", "esc,esc", "", "")
    else {
        panic!("bad storage should repair");
    };
    assert_eq!(settings.font_size().to_storage(), "11");
    assert_eq!(settings.directional_control().to_storage(), "joystick");
    assert_eq!(
        settings.shortcuts().to_storage(),
        "esc,!tab,!ctrl,!alt,!interrupt,!backspace,!left,!up,!down,!right,!home,!end"
    );
}

#[test]
fn font_size_step_clamps_to_supported_range() {
    assert_eq!(TerminalFontSize::MIN.step(-1), TerminalFontSize::MIN);
    assert_eq!(TerminalFontSize::DEFAULT.step(1).as_px(), 12);
    assert_eq!(TerminalFontSize::MAX.step(1), TerminalFontSize::MAX);
}

#[test]
fn default_shortcut_storage_loads_all_enabled_in_order() {
    let TerminalShortcutLoad::Valid(order) =
        ShortcutOrder::from_storage(ShortcutOrder::DEFAULT_STORAGE)
    else {
        panic!("default shortcut storage should be valid");
    };
    let shortcut_ids: Vec<_> = order.slots().iter().map(|slot| slot.id()).collect();
    assert_eq!(shortcut_ids, ShortcutId::ALL);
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
fn terminal_theme_all_has_five_unique_ids_ayu_mirage_first() {
    let theme_ids: Vec<_> = TerminalTheme::ALL.iter().map(|theme| theme.id()).collect();
    assert_eq!(
        theme_ids,
        [
            "ayu-mirage",
            "one-dark-pro",
            "catppuccin-mocha",
            "gruvbox-dark",
            "tokyo-night",
        ]
    );
    assert_eq!(TerminalTheme::ALL[0], TerminalTheme::AyuMirage);
    let mut sorted = theme_ids.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted.len(), 5, "ids must be unique");
}

#[test]
fn terminal_theme_switcher_wraps_in_catalog_order() {
    for themes in TerminalTheme::ALL.windows(2) {
        assert_eq!(themes[0].next(), themes[1]);
    }
    assert_eq!(TerminalTheme::TokyoNight.next(), TerminalTheme::AyuMirage);
}

#[test]
fn terminal_theme_repair_maps_empty_and_known_and_unknown() {
    assert_eq!(TerminalTheme::repair("").0, TerminalTheme::AyuMirage);
    assert!(TerminalTheme::repair("").1.is_none());
    assert_eq!(
        TerminalTheme::repair("ayu-mirage").0,
        TerminalTheme::AyuMirage
    );
    assert!(TerminalTheme::repair("ayu-mirage").1.is_none());
    let (one_dark_pro, one_dark_pro_issue) = TerminalTheme::repair("one-dark-pro");
    assert_eq!(one_dark_pro.id(), "one-dark-pro");
    assert!(one_dark_pro_issue.is_none());
    let (retired, retired_issue) = TerminalTheme::repair("ayu-light");
    assert_eq!(retired, TerminalTheme::AyuMirage);
    assert_eq!(
        retired_issue,
        Some(TerminalSettingsIssue::UnknownTerminalTheme {
            raw: "ayu-light".into()
        })
    );
    let (repaired, issue) = TerminalTheme::repair("bogus");
    assert_eq!(repaired, TerminalTheme::AyuMirage);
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
fn terminal_directional_control_catalog_matches_storage_values() {
    assert_eq!(
        TerminalDirectionalControl::ALL.map(TerminalDirectionalControl::id),
        ["joystick", "dpad", "none"]
    );
    assert_eq!(
        TerminalDirectionalControl::DEFAULT,
        TerminalDirectionalControl::Joystick
    );
}

#[test]
fn terminal_directional_control_repairs_empty_known_and_unknown_values() {
    assert_eq!(
        TerminalDirectionalControl::repair(""),
        (TerminalDirectionalControl::Joystick, None)
    );
    assert_eq!(
        TerminalDirectionalControl::repair("dpad"),
        (TerminalDirectionalControl::Dpad, None)
    );
    assert_eq!(
        TerminalDirectionalControl::repair("none"),
        (TerminalDirectionalControl::None, None)
    );
    assert_eq!(
        TerminalDirectionalControl::repair("buttons"),
        (
            TerminalDirectionalControl::Joystick,
            Some(TerminalSettingsIssue::UnknownDirectionalControl {
                raw: "buttons".into()
            })
        )
    );
}

#[test]
fn terminal_directional_control_roundtrips_through_storage() {
    for directional_control in TerminalDirectionalControl::ALL {
        assert_eq!(
            TerminalDirectionalControl::repair(&directional_control.to_storage()).0,
            directional_control
        );
    }
}

#[test]
fn terminal_settings_load_repairs_unknown_directional_control() {
    let TerminalSettingsLoad::Repaired { settings, issues } = load_terminal_settings(
        "11",
        ShortcutOrder::DEFAULT_STORAGE,
        "ayu-mirage",
        "buttons",
    ) else {
        panic!("unknown directional control should repair");
    };

    assert_eq!(
        settings.directional_control(),
        TerminalDirectionalControl::Joystick
    );
    assert_eq!(
        issues,
        vec![TerminalSettingsIssue::UnknownDirectionalControl {
            raw: "buttons".into()
        }]
    );
}
