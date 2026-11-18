//! Keyboard walking of the rows and the shader roles, font and theme list search, and lists or a
//! shader catalog that fail to read.

use super::*;

fn font_list(panel: &AppearancePanel) -> ChoiceListView<FontFamily> {
    match panel.view().expanded {
        Some(ExpandedView::Fonts(list)) => Some(list),
        _ => None,
    }
    .unwrap()
}

#[test]
fn the_keyboard_walks_the_rows_and_the_shader_roles_and_esc_collapses_before_closing() {
    let mut panel = panel();
    assert_eq!(panel.view().keyboard_row, None);
    panel.command(AppearanceCommand::Up);
    assert_eq!(panel.view().keyboard_row, Some(AppearanceRow::EditedWindow));
    panel.command(AppearanceCommand::Down);
    assert_eq!(panel.view().keyboard_row, Some(AppearanceRow::Shaders));
    panel.command(AppearanceCommand::Down);
    assert_eq!(
        panel.view().keyboard_row,
        Some(AppearanceRow::ShaderRole(ShaderRole::Landscape))
    );
    panel.command(AppearanceCommand::Down);
    panel.command(AppearanceCommand::Down);
    panel.command(AppearanceCommand::Reset);
    assert_eq!(shaders(&panel), Vec::<String>::new());
    assert_eq!(
        panel.view().keyboard_row,
        Some(AppearanceRow::ShaderRole(ShaderRole::Trail))
    );
    for _ in 0..12 {
        panel.command(AppearanceCommand::Down);
    }
    assert_eq!(panel.view().keyboard_row, Some(AppearanceRow::TabTitle));
    panel.command(AppearanceCommand::Right);
    assert_eq!(panel.view().tab_title, TerminalTabTitleMode::Terminal);

    for _ in 0..6 {
        panel.command(AppearanceCommand::Up);
    }
    assert_eq!(panel.view().keyboard_row, Some(AppearanceRow::ShaderFps));
    panel.command(AppearanceCommand::Right);
    assert_eq!(panel.view().shader_fps.value, ShaderFrameRate::CHOICES[2]);
    panel.command(AppearanceCommand::Reset);
    assert_eq!(panel.view().shader_fps.value, ShaderFrameRate::default());

    panel.command(AppearanceCommand::Up);
    panel.command(AppearanceCommand::Up);
    panel.command(AppearanceCommand::Activate);
    assert_eq!(strip(&panel).role, ShaderRole::Overlay);
    assert_eq!(panel.command(AppearanceCommand::Dismiss), None);
    assert_eq!(panel.view().expanded, None);
    assert_eq!(
        panel.command(AppearanceCommand::Dismiss),
        Some(PanelEffect::ClosePanel)
    );
}

#[test]
fn font_and_theme_lists_search_and_arrows_choose_the_next_match() {
    let mut panel = panel();
    panel.command(AppearanceCommand::ToggleList(AppearanceRow::Font));
    panel.command(AppearanceCommand::Search("invented".to_owned()));
    let list = font_list(&panel);
    let rows: Vec<_> = list
        .rows
        .iter()
        .map(|row| (row.choice.as_ref().to_owned(), row.chosen, row.ghostty))
        .collect();
    assert_eq!(
        rows,
        [
            ("Invented Mono".to_owned(), true, true),
            ("Invented Mono Light".to_owned(), false, false),
        ]
    );
    panel.command(AppearanceCommand::Down);
    panel.command(AppearanceCommand::Down);
    assert_eq!(panel.draft().main.font, Some(font("Invented Mono Light")));
    panel.command(AppearanceCommand::Up);
    assert_eq!(panel.draft().main.font, Some(font("Invented Mono")));
    panel.command(AppearanceCommand::Activate);
    assert_eq!(panel.view().expanded, None);

    // Collapsed, Left and Right step through every theme.
    panel.command(AppearanceCommand::Step {
        row: AppearanceRow::Theme,
        forward: true,
    });
    assert_eq!(panel.draft().main.theme, Some(theme("Invented Tide")));
    panel.command(AppearanceCommand::Step {
        row: AppearanceRow::Theme,
        forward: true,
    });
    assert_eq!(panel.draft().main.theme, Some(theme("Invented Dusk")));
}

#[test]
fn a_list_that_fails_to_read_again_keeps_the_earlier_one_and_says_why_until_a_read_succeeds() {
    let mut panel = panel();
    panel.command(AppearanceCommand::ToggleList(AppearanceRow::Font));
    let earlier = font_list(&panel).rows;
    let swatch = panel.view().theme_swatch;
    assert!(swatch.is_some());

    panel.set_choices(AppearanceChoices::unread(&ChoiceReadError::Stopped));
    let list = font_list(&panel);
    assert_eq!(list.rows, earlier);
    assert!(!list.loading);
    assert_eq!(
        list.failure.as_deref(),
        Some("Showing the fonts read earlier; reading them again failed: it stopped unexpectedly")
    );
    assert_eq!(panel.view().theme_swatch, swatch);
    panel.command(AppearanceCommand::Down);
    assert_eq!(panel.draft().main.font, Some(font("Invented Mono Light")));

    panel.set_choices(choices());
    assert_eq!(font_list(&panel).failure, None);
}

#[test]
fn a_list_that_never_read_says_why_instead_of_reading_or_matching_nothing() {
    let mut panel = AppearancePanel::new(state(), DesktopWindow::Main);
    panel.command(AppearanceCommand::ToggleList(AppearanceRow::Font));
    assert!(font_list(&panel).loading);

    panel.set_choices(AppearanceChoices {
        fonts: Err(ChoiceReadError::Fonts(
            "fontconfig could not load its configuration".to_owned(),
        )),
        ..choices()
    });
    let list = font_list(&panel);
    assert!(!list.loading);
    assert_eq!(list.rows, Vec::new());
    assert_eq!(
        list.failure.as_deref(),
        Some("Reading the fonts failed: fontconfig could not load its configuration")
    );
}

#[test]
fn a_shader_catalog_that_fails_to_read_again_keeps_its_shaders_and_highlight() {
    let mut panel = panel();
    panel.command(AppearanceCommand::ToggleList(AppearanceRow::ShaderRole(
        ShaderRole::Cursor,
    )));
    panel.command(AppearanceCommand::Right);
    let pulse = index(&panel, "pulse");
    let revision = panel.revision();
    let cards = strip(&panel).cards;

    panel.set_choices(AppearanceChoices {
        shaders: Err(ChoiceReadError::Stopped),
        ..choices()
    });
    assert_eq!(index(&panel, "pulse"), pulse);
    assert_eq!(highlighted(&panel).as_deref(), Some("Pulse"));
    assert_eq!(panel.revision(), revision);
    let strip = strip(&panel);
    assert_eq!(strip.cards, cards);
    assert_eq!(
        strip.notice.as_deref(),
        Some(
            "Showing the shaders read earlier; reading them again failed: it stopped unexpectedly"
        )
    );
}
