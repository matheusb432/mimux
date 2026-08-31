use super::*;

fn repaired_settings(load: TerminalSettingsLoad) -> (TerminalSettings, Vec<TerminalSettingsIssue>) {
    match load {
        TerminalSettingsLoad::Repaired { settings, issues } => Some((settings, issues)),
        TerminalSettingsLoad::Valid(_) => None,
    }
    .unwrap()
}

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
    let load = load_terminal_settings("huge", "", "");
    let (settings, issues) = repaired_settings(load);
    assert_eq!(settings.font_size(), TerminalFontSize::DEFAULT);
    assert_eq!(
        issues,
        vec![TerminalSettingsIssue::InvalidFontSize { raw: "huge".into() }]
    );
}

#[test]
fn out_of_range_font_size_repairs_by_clamping() {
    let load = load_terminal_settings("42", "", "");
    let (settings, issues) = repaired_settings(load);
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
    let high = load_terminal_settings("999", "", "");
    let (high_settings, high_issues) = repaired_settings(high);
    assert_eq!(high_settings.font_size(), TerminalFontSize::MAX);
    assert_eq!(
        high_issues,
        vec![TerminalSettingsIssue::FontSizeOutOfRange {
            raw: "999".into(),
            min: 10,
            max: 20,
        }]
    );

    let very_high = load_terminal_settings("999999", "", "");
    let (very_high_settings, very_high_issues) = repaired_settings(very_high);
    assert_eq!(very_high_settings.font_size(), TerminalFontSize::MAX);
    assert_eq!(
        very_high_issues,
        vec![TerminalSettingsIssue::FontSizeOutOfRange {
            raw: "999999".into(),
            min: 10,
            max: 20,
        }]
    );

    let low = load_terminal_settings("-1", "", "");
    let (low_settings, low_issues) = repaired_settings(low);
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
    let (settings, _) = repaired_settings(load_terminal_settings("oops", "", ""));
    assert_eq!(settings.font_size().to_storage(), "11");
    assert_eq!(settings.directional_control().to_storage(), "joystick");
}

#[test]
fn font_size_step_clamps_to_supported_range() {
    assert_eq!(TerminalFontSize::MIN.step(-1), TerminalFontSize::MIN);
    assert_eq!(TerminalFontSize::DEFAULT.step(1).as_px(), 12);
    assert_eq!(TerminalFontSize::MAX.step(1), TerminalFontSize::MAX);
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
    let (settings, issues) =
        repaired_settings(load_terminal_settings("11", "ayu-mirage", "buttons"));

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
