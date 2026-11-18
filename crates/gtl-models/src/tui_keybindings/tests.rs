use serde_json::json;
use strum::VariantArray as _;

use super::{
    InvalidTuiKeybindings, ParseTuiChordError, ParseTuiChordsError, TuiChord, TuiChords, TuiKey,
    TuiKeybindingAction, TuiKeybindingScope, TuiKeybindings, TuiModifier,
};

fn chord(raw: &str) -> TuiChord {
    raw.parse().unwrap()
}

fn chords(raw: &[&str]) -> TuiChords {
    TuiChords::parse_all(raw.iter().copied()).unwrap()
}

#[test]
fn defaults_bind_every_action() {
    let expected = [
        (TuiKeybindingAction::MoveUp, "k, Up"),
        (TuiKeybindingAction::MoveDown, "j, Down"),
        (TuiKeybindingAction::MoveLeft, "h, Left"),
        (TuiKeybindingAction::MoveRight, "l, Right"),
        (TuiKeybindingAction::HalfPageUp, "ctrl+u"),
        (TuiKeybindingAction::HalfPageDown, "ctrl+d"),
        (TuiKeybindingAction::PageUp, "b, PageUp"),
        (TuiKeybindingAction::PageDown, "Space, PageDown"),
        (TuiKeybindingAction::GoToStart, "g, Home"),
        (TuiKeybindingAction::GoToEnd, "G, End"),
        (TuiKeybindingAction::PreviousHunk, "("),
        (TuiKeybindingAction::NextHunk, ")"),
        (TuiKeybindingAction::PreviousFile, "{"),
        (TuiKeybindingAction::NextFile, "}"),
        (TuiKeybindingAction::PreviousProject, "["),
        (TuiKeybindingAction::NextProject, "]"),
        (TuiKeybindingAction::SortFiles, "s"),
        (TuiKeybindingAction::Select, "Enter"),
        (TuiKeybindingAction::ShowDiff, "D"),
        (TuiKeybindingAction::ToggleCommitSearch, "H"),
        (TuiKeybindingAction::Search, "/"),
        (TuiKeybindingAction::NextMatch, "n"),
        (TuiKeybindingAction::PreviousMatch, "N"),
        (TuiKeybindingAction::ToggleWrap, "w"),
        (TuiKeybindingAction::ToggleFullContext, "c"),
        (TuiKeybindingAction::Refresh, "r"),
        (TuiKeybindingAction::Push, "p"),
        (TuiKeybindingAction::ConfirmPush, "Enter, y, Y"),
        (TuiKeybindingAction::CancelPush, "Esc, n, N, q"),
        (TuiKeybindingAction::OpenProjects, "P"),
        (TuiKeybindingAction::OpenOverview, "D"),
        (TuiKeybindingAction::OpenSettings, ","),
        (TuiKeybindingAction::FilterProjects, "f"),
        (TuiKeybindingAction::ToggleProjectScope, "a"),
        (TuiKeybindingAction::SortProjects, "s"),
        (TuiKeybindingAction::EditProject, "e"),
        (TuiKeybindingAction::ToggleProjectPaused, "z"),
        (TuiKeybindingAction::OpenConfigFile, "e"),
        (TuiKeybindingAction::ResetSettings, "X"),
        (TuiKeybindingAction::Help, "?"),
        (TuiKeybindingAction::Quit, "q, Esc"),
    ];
    let defaults = TuiKeybindings::default();
    assert_eq!(
        defaults
            .iter()
            .map(|(action, chords)| (action, chords.to_string()))
            .collect::<Vec<_>>(),
        expected
            .map(|(action, chords)| (action, chords.to_owned()))
            .to_vec()
    );
    assert_eq!(TuiKeybindings::try_from_overrides([]), Ok(defaults));
}

#[test]
fn chords_parse_case_insensitive_names_and_print_one_config_form() {
    for (raw, printed) in [
        ("j", "j"),
        ("G", "G"),
        ("{", "{"),
        ("+", "+"),
        (" ", "Space"),
        ("space", "Space"),
        ("down", "Down"),
        ("PAGEDOWN", "PageDown"),
        ("escape", "Esc"),
        ("f5", "F5"),
        ("Ctrl+D", "ctrl+d"),
        ("control+space", "ctrl+Space"),
        ("alt++", "alt++"),
        ("alt+x", "alt+x"),
        ("shift+alt+up", "alt+shift+Up"),
        ("shift+tab", "shift+Tab"),
        ("BackTab", "shift+Tab"),
        ("alt+shift+Tab", "alt+shift+Tab"),
        ("ctrl+Home", "ctrl+Home"),
    ] {
        let parsed = chord(raw);
        assert_eq!(parsed.to_string(), printed, "{raw}");
        assert_eq!(chord(&parsed.to_string()), parsed, "{raw}");
    }
    assert_eq!(chord("shift+Tab").key(), TuiKey::BackTab);
    assert!(!chord("shift+Tab").modifiers().contains(TuiModifier::Shift));
    assert_ne!(chord("g"), chord("G"));
}

#[test]
fn chords_terminals_cannot_tell_apart_are_rejected() {
    for (raw, reported_as) in [
        ("ctrl+i", "Tab"),
        ("ctrl+m", "Enter"),
        ("ctrl+h", "Backspace"),
        ("ctrl+Tab", "Tab"),
        ("ctrl+Enter", "Enter"),
        ("shift+Enter", "Enter"),
        ("ctrl+Esc", "Esc"),
        ("ctrl+Backspace", "ctrl+h"),
    ] {
        assert!(
            matches!(
                raw.parse::<TuiChord>(),
                Err(ParseTuiChordError::Indistinguishable { reported_as: reported, .. })
                    if reported == reported_as
            ),
            "{raw}"
        );
    }
    for raw in ["ctrl+1", "ctrl+[", "ctrl+shift+Tab"] {
        assert!(
            matches!(
                raw.parse::<TuiChord>(),
                Err(ParseTuiChordError::Unreportable { .. })
            ),
            "{raw}"
        );
    }
    assert_eq!(
        "ctrl+C".parse::<TuiChord>(),
        Err(ParseTuiChordError::ReservedQuit)
    );
    assert_eq!(
        "shift+g".parse::<TuiChord>(),
        Err(ParseTuiChordError::ShiftedCharacter { character: 'g' })
    );
    assert_eq!(
        "ctrl+shift+a".parse::<TuiChord>(),
        Err(ParseTuiChordError::ShiftedCharacter { character: 'a' })
    );
}

#[test]
fn malformed_chords_report_the_offending_token() {
    assert_eq!("".parse::<TuiChord>(), Err(ParseTuiChordError::Empty));
    for raw in ["ctrl+", "+x", "++", "ctrl++x"] {
        assert_eq!(
            raw.parse::<TuiChord>(),
            Err(ParseTuiChordError::EmptyToken),
            "{raw}"
        );
    }
    for (raw, token) in [("hyper+x", "hyper"), ("F13", "F13"), ("ctrl+Fn", "Fn")] {
        assert_eq!(
            raw.parse::<TuiChord>(),
            Err(ParseTuiChordError::UnsupportedToken {
                token: token.to_owned()
            }),
            "{raw}"
        );
    }
    assert_eq!(
        "alt+alt+x".parse::<TuiChord>(),
        Err(ParseTuiChordError::DuplicateModifier { modifier: "alt" })
    );
    assert_eq!(
        "\t".parse::<TuiChord>(),
        Err(ParseTuiChordError::ControlCharacter { character: '\t' })
    );
}

#[test]
fn chord_lists_unbind_collapse_duplicates_and_stay_bounded() {
    assert!(chords(&[]).is_empty());
    assert!("none".parse::<TuiChords>().unwrap().is_empty());
    assert_eq!(chords(&["j", "Down", "j"]).to_string(), "j, Down");
    assert_eq!(
        TuiChords::parse_all(["a", "b", "c", "d", "e", "f", "g", "h", "i"]),
        Err(ParseTuiChordsError::TooMany)
    );
    assert!(matches!(
        TuiChords::parse_all(["j", "ctrl+c"]),
        Err(ParseTuiChordsError::Chord { chord, .. }) if chord == "ctrl+c"
    ));
}

#[test]
fn a_chord_may_repeat_across_scopes_but_not_within_one() {
    assert_eq!(
        TuiKeybindings::try_from_overrides([(TuiKeybindingAction::Search, chords(&["w"]))]),
        Err(InvalidTuiKeybindings::Conflict {
            first: TuiKeybindingAction::Search,
            second: TuiKeybindingAction::ToggleWrap,
            chord: chord("w"),
            scope: TuiKeybindingScope::Diff,
        })
    );
    assert_eq!(
        TuiKeybindings::try_from_overrides([(TuiKeybindingAction::Select, chords(&["j"]))]),
        Err(InvalidTuiKeybindings::Conflict {
            first: TuiKeybindingAction::MoveDown,
            second: TuiKeybindingAction::Select,
            chord: chord("j"),
            scope: TuiKeybindingScope::Help,
        })
    );
    assert!(matches!(
        TuiKeybindings::try_from_overrides([(TuiKeybindingAction::ConfirmPush, chords(&["q"]))]),
        Err(InvalidTuiKeybindings::Conflict {
            scope: TuiKeybindingScope::Dialog,
            ..
        })
    ));
    let bindings = TuiKeybindings::try_from_overrides([
        (TuiKeybindingAction::CancelPush, chords(&["v", "Esc"])),
        (TuiKeybindingAction::NextHunk, chords(&["Enter"])),
    ])
    .unwrap();
    assert_eq!(
        bindings.action(TuiKeybindingScope::Dialog, chord("v")),
        Some(TuiKeybindingAction::CancelPush)
    );
    assert_eq!(bindings.action(TuiKeybindingScope::Diff, chord("v")), None);
    assert_eq!(
        bindings.action(TuiKeybindingScope::Diff, chord("Enter")),
        Some(TuiKeybindingAction::NextHunk)
    );
    assert_eq!(
        bindings.action(TuiKeybindingScope::Overview, chord("Enter")),
        Some(TuiKeybindingAction::Select)
    );
}

#[test]
fn lookup_follows_the_scope_and_the_rebound_chords() {
    let defaults = TuiKeybindings::default();
    for (scope, raw, expected) in [
        (
            TuiKeybindingScope::Diff,
            "q",
            Some(TuiKeybindingAction::Quit),
        ),
        (
            TuiKeybindingScope::Dialog,
            "q",
            Some(TuiKeybindingAction::CancelPush),
        ),
        (TuiKeybindingScope::Diff, "Enter", None),
        (
            TuiKeybindingScope::Help,
            "Space",
            Some(TuiKeybindingAction::PageDown),
        ),
        (
            TuiKeybindingScope::Diff,
            "(",
            Some(TuiKeybindingAction::PreviousHunk),
        ),
        (
            TuiKeybindingScope::Diff,
            ")",
            Some(TuiKeybindingAction::NextHunk),
        ),
        (
            TuiKeybindingScope::Diff,
            "}",
            Some(TuiKeybindingAction::NextFile),
        ),
        (
            TuiKeybindingScope::Diff,
            "[",
            Some(TuiKeybindingAction::PreviousProject),
        ),
        (
            TuiKeybindingScope::Overview,
            "]",
            Some(TuiKeybindingAction::NextProject),
        ),
        (TuiKeybindingScope::Projects, "[", None),
        (TuiKeybindingScope::Diff, "s", None),
        (TuiKeybindingScope::Diff, "H", None),
        (TuiKeybindingScope::Diff, "u", None),
    ] {
        assert_eq!(
            defaults.action(scope, chord(raw)),
            expected,
            "{scope} {raw}"
        );
    }
    let rebound = TuiKeybindings::try_from_overrides([(
        TuiKeybindingAction::MoveDown,
        chords(&["x", "Down"]),
    )])
    .unwrap();
    assert_eq!(
        rebound.action(TuiKeybindingScope::Diff, chord("x")),
        Some(TuiKeybindingAction::MoveDown)
    );
    assert_eq!(rebound.action(TuiKeybindingScope::Diff, chord("j")), None);
}

#[test]
fn screen_scopes_reuse_letters_for_their_own_actions() {
    let defaults = TuiKeybindings::default();
    for (scope, raw, expected) in [
        (
            TuiKeybindingScope::Projects,
            "e",
            Some(TuiKeybindingAction::EditProject),
        ),
        (
            TuiKeybindingScope::Settings,
            "e",
            Some(TuiKeybindingAction::OpenConfigFile),
        ),
        (TuiKeybindingScope::Diff, "e", None),
        (
            TuiKeybindingScope::Projects,
            "s",
            Some(TuiKeybindingAction::SortProjects),
        ),
        (
            TuiKeybindingScope::Overview,
            "s",
            Some(TuiKeybindingAction::SortFiles),
        ),
        (
            TuiKeybindingScope::Diff,
            ",",
            Some(TuiKeybindingAction::OpenSettings),
        ),
        (
            TuiKeybindingScope::Diff,
            "P",
            Some(TuiKeybindingAction::OpenProjects),
        ),
        (TuiKeybindingScope::Help, "P", None),
        (
            TuiKeybindingScope::Overview,
            "D",
            Some(TuiKeybindingAction::ShowDiff),
        ),
        (
            TuiKeybindingScope::Diff,
            "D",
            Some(TuiKeybindingAction::OpenOverview),
        ),
        (
            TuiKeybindingScope::Projects,
            "D",
            Some(TuiKeybindingAction::OpenOverview),
        ),
        (
            TuiKeybindingScope::Overview,
            "H",
            Some(TuiKeybindingAction::ToggleCommitSearch),
        ),
        (
            TuiKeybindingScope::Overview,
            "Enter",
            Some(TuiKeybindingAction::Select),
        ),
        (
            TuiKeybindingScope::Overview,
            "a",
            Some(TuiKeybindingAction::ToggleProjectScope),
        ),
        (TuiKeybindingScope::Diff, "a", None),
        (TuiKeybindingScope::Overview, "u", None),
    ] {
        assert_eq!(
            defaults.action(scope, chord(raw)),
            expected,
            "{scope} {raw}"
        );
    }
}

#[test]
fn serialized_bindings_round_trip_and_revalidate() {
    let bindings = TuiKeybindings::try_from_overrides([
        (TuiKeybindingAction::Quit, chords(&["x"])),
        (TuiKeybindingAction::Push, chords(&[])),
    ])
    .unwrap();
    let value = serde_json::to_value(&bindings).unwrap();
    assert_eq!(value["quit"], json!(["x"]));
    assert_eq!(value["push"], json!([]));
    assert_eq!(value["page_down"], json!(["Space", "PageDown"]));
    assert_eq!(
        value.as_object().unwrap().len(),
        TuiKeybindingAction::VARIANTS.len()
    );
    assert_eq!(
        serde_json::from_value::<TuiKeybindings>(value.clone()).unwrap(),
        bindings
    );

    let mut conflicting = value.clone();
    conflicting["search"] = json!(["w"]);
    assert!(serde_json::from_value::<TuiKeybindings>(conflicting).is_err());
    let mut incomplete = value.clone();
    incomplete.as_object_mut().unwrap().remove("help");
    assert!(serde_json::from_value::<TuiKeybindings>(incomplete).is_err());
    let mut unknown = value;
    unknown["teleport"] = json!(["t"]);
    assert!(serde_json::from_value::<TuiKeybindings>(unknown).is_err());
}
