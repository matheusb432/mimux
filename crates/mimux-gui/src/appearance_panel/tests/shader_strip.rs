//! The shader strip: browsing a role's cards, the highlighted card's preview, keeping cards,
//! switching roles, how soon shader previews go out, the shaders that move the cursor, and the
//! cards' titles.

use super::*;

fn panel_cataloguing(shaders: &[(&str, ShaderRole)]) -> AppearancePanel {
    let mut panel = AppearancePanel::new(state(), DesktopWindow::Main);
    panel.set_choices(choices_cataloguing(shaders));
    panel
}

#[test]
fn a_strip_lists_none_then_its_roles_shaders_by_title_and_arrows_stop_at_either_end() {
    let mut panel = panel_cataloguing(&[
        ("pulse", ShaderRole::Cursor),
        ("cursor_zap", ShaderRole::Cursor),
        ("beam", ShaderRole::Cursor),
        ("scanlines", ShaderRole::Overlay),
        ("film-grain", ShaderRole::Overlay),
    ]);
    panel.command(AppearanceCommand::ToggleList(AppearanceRow::ShaderRole(
        ShaderRole::Cursor,
    )));
    assert_eq!(cards(&panel), ["None*", "Beam", "Pulse", "Zap"]);
    assert_eq!(highlighted(&panel).as_deref(), Some("None"));
    let counts: Vec<_> = strip(&panel)
        .tabs
        .iter()
        .map(|tab| (tab.role, tab.count))
        .collect();
    assert_eq!(
        counts,
        [
            (ShaderRole::Landscape, 0),
            (ShaderRole::Cursor, 3),
            (ShaderRole::Trail, 0),
            (ShaderRole::Typing, 0),
            (ShaderRole::Overlay, 2),
        ]
    );

    panel.command(AppearanceCommand::Left);
    assert_eq!(highlighted(&panel).as_deref(), Some("None"));
    let browsed: Vec<_> = (0..4)
        .map(|_| {
            panel.command(AppearanceCommand::Right);
            highlighted(&panel).unwrap()
        })
        .collect();
    assert_eq!(browsed, ["Beam", "Pulse", "Zap", "Zap"]);
    panel.command(AppearanceCommand::Left);
    assert_eq!(highlighted(&panel).as_deref(), Some("Pulse"));

    panel.command(AppearanceCommand::ShowStripRole(ShaderRole::Overlay));
    assert_eq!(cards(&panel), ["Film grain", "Scanlines"]);
    assert_eq!(highlighted(&panel).as_deref(), Some("Film grain"));
    panel.command(AppearanceCommand::Left);
    assert_eq!(highlighted(&panel).as_deref(), Some("Film grain"));
}

#[test]
fn the_highlighted_card_previews_in_its_roles_place_and_activate_keeps_it_in_the_draft() {
    let mut panel = panel();
    panel.command(AppearanceCommand::ToggleList(AppearanceRow::ShaderRole(
        ShaderRole::Trail,
    )));
    assert_eq!(highlighted(&panel).as_deref(), Some("Comet"));
    assert_eq!(panel.preview_appearance(), *panel.draft());
    let before = panel.revision();
    panel.command(AppearanceCommand::Right);
    assert!(panel.revision() > before);
    assert_eq!(panel.draft().main.shaders, None);
    assert_eq!(
        panel.preview_appearance().main.shaders,
        Some(stack(&["ink-smear"]))
    );
    assert_eq!(cards(&panel), ["None", "Comet*", "Ink smear"]);

    panel.command(AppearanceCommand::Activate);
    assert_eq!(panel.draft().main.shaders, Some(stack(&["ink-smear"])));
    assert_eq!(cards(&panel), ["None", "Comet", "Ink smear*"]);
    assert_eq!(highlighted(&panel).as_deref(), Some("Ink smear"));
    assert_eq!(panel.preview_appearance(), *panel.draft());

    panel.command(AppearanceCommand::Left);
    assert_eq!(
        panel.preview_appearance().main.shaders,
        Some(stack(&["comet"]))
    );
    assert_eq!(panel.command(AppearanceCommand::Dismiss), None);
    assert_eq!(panel.view().expanded, None);
    assert_eq!(panel.preview_appearance(), *panel.draft());
    assert_eq!(panel.draft().main.shaders, Some(stack(&["ink-smear"])));
}

#[test]
fn the_none_card_previews_and_keeps_an_exclusive_role_without_a_shader() {
    let mut panel = panel();
    panel.command(AppearanceCommand::ToggleList(AppearanceRow::ShaderRole(
        ShaderRole::Trail,
    )));
    panel.command(AppearanceCommand::Left);
    assert_eq!(highlighted(&panel).as_deref(), Some("None"));
    assert_eq!(panel.preview_appearance().main.shaders, Some(stack(&[])));
    assert_eq!(panel.draft().main.shaders, None);
    assert!(!panel.cursor_motion());

    panel.command(AppearanceCommand::Activate);
    assert_eq!(panel.draft().main.shaders, Some(stack(&[])));
    assert_eq!(cards(&panel), ["None*", "Comet", "Ink smear"]);
    assert_eq!(shaders(&panel), Vec::<String>::new());

    panel.command(AppearanceCommand::ChooseShader(card(&panel, "comet")));
    assert_eq!(highlighted(&panel).as_deref(), Some("Comet"));
    assert_eq!(panel.draft().main.shaders, Some(stack(&["comet"])));
    panel.command(AppearanceCommand::ChooseShader(StripCard::None));
    assert_eq!(highlighted(&panel).as_deref(), Some("None"));
    assert_eq!(panel.draft().main.shaders, Some(stack(&[])));
}

#[test]
fn a_highlighted_overlay_previews_only_as_activate_or_a_click_turns_it_on_or_off() {
    let mut panel = panel();
    panel.command(AppearanceCommand::ToggleList(AppearanceRow::ShaderRole(
        ShaderRole::Overlay,
    )));
    assert_eq!(cards(&panel), ["Film grain", "Scanlines"]);
    assert_eq!(highlighted(&panel).as_deref(), Some("Film grain"));
    assert_eq!(panel.preview_appearance(), *panel.draft());
    assert_eq!(panel.draft().main.shaders, None);

    panel.command(AppearanceCommand::Activate);
    assert_eq!(
        panel.draft().main.shaders,
        Some(stack(&["comet", "film-grain"]))
    );
    panel.command(AppearanceCommand::Right);
    assert_eq!(panel.preview_appearance(), *panel.draft());
    assert_eq!(cards(&panel), ["Film grain*", "Scanlines"]);
    panel.command(AppearanceCommand::Activate);
    assert_eq!(
        panel.draft().main.shaders,
        Some(stack(&["comet", "scanlines", "film-grain"]))
    );
    panel.command(AppearanceCommand::Activate);
    assert_eq!(
        panel.draft().main.shaders,
        Some(stack(&["comet", "film-grain"]))
    );
    assert_eq!(panel.preview_appearance(), *panel.draft());
    assert_eq!(cards(&panel), ["Film grain*", "Scanlines"]);
    panel.command(AppearanceCommand::ChooseShader(card(&panel, "scanlines")));
    assert_eq!(cards(&panel), ["Film grain*", "Scanlines*"]);

    // Opening again highlights the first overlay the stack runs.
    panel.command(AppearanceCommand::Dismiss);
    panel.command(AppearanceCommand::ToggleList(AppearanceRow::ShaderRole(
        ShaderRole::Overlay,
    )));
    assert_eq!(highlighted(&panel).as_deref(), Some("Scanlines"));
}

#[test]
fn up_and_down_show_the_strip_on_the_neighbouring_role_highlighting_what_it_keeps() {
    let mut panel = panel();
    panel.command(AppearanceCommand::Down);
    assert_eq!(panel.view().keyboard_row, Some(AppearanceRow::Shaders));
    panel.command(AppearanceCommand::Activate);
    assert_eq!(strip(&panel).role, ShaderRole::Landscape);
    panel.command(AppearanceCommand::Up);
    assert_eq!(strip(&panel).role, ShaderRole::Landscape);
    let shown: Vec<_> = (0..5)
        .map(|_| {
            panel.command(AppearanceCommand::Down);
            (strip(&panel).role, highlighted(&panel).unwrap())
        })
        .collect();
    assert_eq!(
        shown,
        [
            (ShaderRole::Cursor, "None".to_owned()),
            (ShaderRole::Trail, "Comet".to_owned()),
            (ShaderRole::Typing, "None".to_owned()),
            (ShaderRole::Overlay, "Film grain".to_owned()),
            (ShaderRole::Overlay, "Film grain".to_owned()),
        ]
    );
    assert_eq!(
        panel.view().keyboard_row,
        Some(AppearanceRow::ShaderRole(ShaderRole::Overlay))
    );
    assert_eq!(panel.draft().main.shaders, None);
}

#[test]
fn revert_returns_the_open_strip_to_what_the_saved_choices_keep() {
    let mut panel = panel();
    panel.command(AppearanceCommand::ToggleList(AppearanceRow::ShaderRole(
        ShaderRole::Trail,
    )));
    panel.command(AppearanceCommand::Right);
    panel.command(AppearanceCommand::Activate);
    panel.command(AppearanceCommand::Revert);
    assert_eq!(panel.draft(), &state().saved);
    assert_eq!(highlighted(&panel).as_deref(), Some("Comet"));
    assert_eq!(panel.preview_appearance(), *panel.draft());
}

#[test]
fn shader_choices_preview_at_once_while_other_values_wait_for_the_draft_to_settle() {
    let mut panel = panel();
    panel.command(AppearanceCommand::ToggleList(AppearanceRow::ShaderRole(
        ShaderRole::Trail,
    )));
    panel.command(AppearanceCommand::Right);
    assert_eq!(panel.preview_delay(), Duration::ZERO);
    panel.command(AppearanceCommand::Step {
        row: AppearanceRow::Size,
        forward: true,
    });
    assert_eq!(panel.preview_delay(), PREVIEW_DEBOUNCE);
    panel.command(AppearanceCommand::ChooseShader(card(&panel, "comet")));
    assert_eq!(panel.preview_delay(), Duration::ZERO);
    panel.command(AppearanceCommand::SetOpacity(Opacity::try_new(80).unwrap()));
    assert_eq!(panel.preview_delay(), PREVIEW_DEBOUNCE);
    panel.command(AppearanceCommand::Left);
    assert_eq!(panel.preview_delay(), Duration::ZERO);
}

#[test]
fn highlighted_trail_cursor_and_typing_shaders_move_the_cursor_but_scenes_and_overlays_do_not() {
    let mut panel = panel_cataloguing(&[
        ("comet", ShaderRole::Trail),
        ("pulse", ShaderRole::Cursor),
        ("keystroke_sparks", ShaderRole::Typing),
        ("jungle_canopy", ShaderRole::Landscape),
        ("scanlines", ShaderRole::Overlay),
    ]);
    let motion: Vec<_> = STRIP_ROLES
        .into_iter()
        .map(|role| {
            panel.command(AppearanceCommand::ShowStripRole(role));
            panel.command(AppearanceCommand::Right);
            (highlighted(&panel).unwrap(), panel.cursor_motion())
        })
        .collect();
    assert_eq!(
        motion,
        [
            ("Jungle canopy".to_owned(), false),
            ("Pulse".to_owned(), true),
            ("Comet".to_owned(), true),
            ("Keystroke sparks".to_owned(), true),
            ("Scanlines".to_owned(), false),
        ]
    );
    panel.command(AppearanceCommand::ShowStripRole(ShaderRole::Typing));
    assert!(!panel.cursor_motion());
    panel.command(AppearanceCommand::ShowStripRole(ShaderRole::Trail));
    assert!(panel.cursor_motion());
    panel.command(AppearanceCommand::Dismiss);
    assert!(!panel.cursor_motion());
}

#[test]
fn a_cursor_shader_previewed_for_another_window_leaves_this_windows_cursor_still() {
    let mut panel = panel();
    panel.command(AppearanceCommand::SetEditedWindow(DesktopWindow::Quake));
    panel.command(AppearanceCommand::ToggleList(AppearanceRow::ShaderRole(
        ShaderRole::Cursor,
    )));
    panel.command(AppearanceCommand::Right);
    assert_eq!(
        panel.preview_appearance().quake.shaders,
        Some(stack(&["comet", "pulse"]))
    );
    assert!(!panel.cursor_motion());

    panel.command(AppearanceCommand::SetEditedWindow(DesktopWindow::Main));
    assert_eq!(panel.view().expanded, None);
    panel.command(AppearanceCommand::ToggleList(AppearanceRow::ShaderRole(
        ShaderRole::Cursor,
    )));
    panel.command(AppearanceCommand::Right);
    assert!(panel.cursor_motion());
}

#[test]
fn shader_titles_are_the_file_stems_words_without_a_leading_cursor_word() {
    let titles = [
        "cursor_morpho_pack",
        "jungle_canopy",
        "cursor",
        "cursor-",
        "cursorless_glow",
        "-ripple-",
        "",
    ]
    .map(view::shader_title);
    assert_eq!(
        titles,
        [
            "Morpho pack",
            "Jungle canopy",
            "Cursor",
            "Cursor",
            "Cursorless glow",
            "Ripple",
            "",
        ]
    );
}
