#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

use std::path::PathBuf;

use mimux_client::local_server::shader_catalog::ShaderCatalogLoad;
use mimux_models::{
    ghostty::{
        ShaderPath,
        shader_catalog::{ShaderCatalogEntry, ShaderRole},
    },
    rgb_color::RgbColor,
};

use super::*;

/// Ghostty sets 13 points, the `Invented Dusk` theme, and runs `comet.glsl`; the saved choices
/// pick the `Invented Moss` theme.
fn state() -> AppearanceState {
    AppearanceState {
        saved: Appearance {
            theme: Some(theme("Invented Moss")),
            ..Appearance::default()
        },
        appearance: Appearance {
            theme: Some(theme("Invented Moss")),
            ..Appearance::default()
        },
        inherited: InheritedAppearance {
            font: Some(font("Invented Mono")),
            font_size_points: 13,
            theme: Some(theme("Invented Dusk")),
            padding_pixels: 8,
            opacity_percent: 100,
            shader_names: vec!["comet.glsl".to_owned()],
            animate: true,
            shader_fps: mimux_models::ghostty::config::ShaderFrameRate::default(),
        },
        preview: AppearancePreview::Saved,
        tab_title_mode: TerminalTabTitleMode::Name,
    }
}

fn font(name: &str) -> FontFamily {
    FontFamily::try_new(name.to_owned()).unwrap()
}

fn theme(name: &str) -> Theme {
    Theme::try_new(name.to_owned()).unwrap()
}

fn path(name: &str) -> ShaderPath {
    ShaderPath::try_new(PathBuf::from(format!("/shaders/{name}.glsl"))).unwrap()
}

/// A trail pair, two overlays, and a cursor shader.
fn choices() -> AppearanceChoices {
    let entry = |name: &str, role: ShaderRole| ShaderCatalogEntry {
        name: name.to_owned(),
        role,
        description: format!("{name} described"),
        render_last: false,
    };
    let files: Vec<PathBuf> = ["comet", "ink-smear", "scanlines", "film-grain", "pulse"]
        .into_iter()
        .map(|name| path(name).into_inner())
        .collect();
    let catalog = ShaderCatalog::from_entries(
        vec![
            entry("comet", ShaderRole::Trail),
            entry("ink-smear", ShaderRole::Trail),
            entry("scanlines", ShaderRole::Overlay),
            entry("film-grain", ShaderRole::Overlay),
            entry("pulse", ShaderRole::Cursor),
        ],
        &files,
    )
    .unwrap();
    let swatch = ThemeSwatch {
        background: RgbColor::from_rgb(0x10, 0x18, 0x20),
        foreground: RgbColor::from_rgb(0xe0, 0xe0, 0xe0),
        accents: [None; ThemeSwatch::ACCENTS_LEN],
    };
    AppearanceChoices {
        themes: ["Invented Dusk", "Invented Moss", "Invented Tide"]
            .into_iter()
            .map(|name| ThemeChoice {
                theme: theme(name),
                swatch: swatch.clone(),
            })
            .collect(),
        fonts: ["Fixture Code", "Invented Mono", "Invented Mono Light"]
            .into_iter()
            .map(font)
            .collect(),
        shaders: ShaderCatalogLoad {
            catalog,
            failure: None,
        },
    }
}

fn panel() -> AppearancePanel {
    let mut panel = AppearancePanel::new(state());
    panel.set_choices(choices());
    panel
}

fn index(panel: &AppearancePanel, name: &str) -> CatalogShaderIndex {
    panel
        .catalog()
        .unwrap()
        .indexed()
        .find(|(_, shader)| shader.name == name)
        .unwrap()
        .0
}

/// The stack's rows as `role name`, an unsaved addition marked `+`.
fn stack(panel: &AppearancePanel) -> Vec<String> {
    panel
        .view()
        .shaders
        .value
        .iter()
        .map(|row| {
            format!(
                "{} {}{}",
                row.role.map_or("?", ShaderRole::name),
                row.name,
                if row.added { "+" } else { "" }
            )
        })
        .collect()
}

/// Sends every request the panel has, answering each with `answer`.
fn requests(panel: &mut AppearancePanel, answer: &Result<(), String>) -> Vec<EditorRequest> {
    std::iter::from_fn(|| {
        let request = panel.next_request()?;
        panel.finished(answer.clone());
        Some(request)
    })
    .collect()
}

fn size(points: u16) -> FontSize {
    FontSize::try_new(points).unwrap()
}

/// The appearance `request` previews; the test fails for another request.
fn previewed(request: Option<EditorRequest>) -> Appearance {
    match request {
        Some(EditorRequest::Preview(appearance)) => Some(appearance),
        _ => None,
    }
    .unwrap()
}

fn font_list(panel: &AppearancePanel) -> ChoiceListView<FontFamily> {
    match panel.view().expanded {
        Some(ExpandedView::Fonts(list)) => Some(list),
        _ => None,
    }
    .unwrap()
}

fn shader_catalog(panel: &AppearancePanel) -> ShaderCatalogView {
    match panel.view().expanded {
        Some(ExpandedView::Shaders(catalog)) => Some(catalog),
        _ => None,
    }
    .unwrap()
}

#[test]
fn custom_marks_follow_the_ghostty_values_and_unsaved_marks_the_saved_choices() {
    let mut panel = panel();
    let view = panel.view();
    assert_eq!(view.theme.value, "Invented Moss");
    assert_eq!(view.theme.inherited, "Invented Dusk");
    assert_eq!(
        view.theme.marks,
        FieldMarks {
            custom: true,
            unsaved: false
        }
    );
    assert_eq!(view.font.value, "Invented Mono");
    assert_eq!(view.font.marks, FieldMarks::default());
    assert!(view.theme_swatch.is_some());
    assert_eq!(view.unsaved, 0);

    panel.command(AppearanceCommand::ChooseFont(font("Fixture Code")));
    panel.command(AppearanceCommand::Step {
        row: AppearanceRow::Size,
        forward: true,
    });
    panel.command(AppearanceCommand::Inherit(AppearanceField::Theme));
    let view = panel.view();
    let custom_unsaved = FieldMarks {
        custom: true,
        unsaved: true,
    };
    assert_eq!(view.font.marks, custom_unsaved);
    assert_eq!((view.size.value, view.size.marks), (14, custom_unsaved));
    assert_eq!(
        view.theme.marks,
        FieldMarks {
            custom: false,
            unsaved: true
        }
    );
    assert_eq!(view.theme.value, "Invented Dusk");
    assert_eq!(view.padding.marks, FieldMarks::default());
    assert_eq!(view.unsaved, 3);
}

#[test]
fn previews_wait_for_the_draft_to_settle_and_go_one_at_a_time() {
    let mut panel = panel();
    panel.command(AppearanceCommand::Step {
        row: AppearanceRow::Size,
        forward: true,
    });
    let first = panel.revision();
    assert_eq!(panel.next_request(), None);
    panel.command(AppearanceCommand::Step {
        row: AppearanceRow::Size,
        forward: true,
    });
    panel.preview_due(first);
    assert_eq!(panel.next_request(), None);

    panel.preview_due(panel.revision());
    let preview = previewed(panel.next_request());
    assert_eq!(preview.font_size, Some(size(15)));
    panel.command(AppearanceCommand::Step {
        row: AppearanceRow::Padding,
        forward: false,
    });
    panel.preview_due(panel.revision());
    assert_eq!(panel.next_request(), None);
    panel.finished(Ok(()));
    let preview = previewed(panel.next_request());
    assert_eq!(preview.padding, Some(Padding::try_new(7).unwrap()));

    // A revision already previewed needs no second preview.
    panel.finished(Ok(()));
    panel.preview_due(panel.revision());
    assert_eq!(panel.next_request(), None);
}

#[test]
fn saving_keeps_the_draft_and_clears_the_unsaved_marks() {
    let mut panel = panel();
    panel.command(AppearanceCommand::SetOpacity(Opacity::try_new(80).unwrap()));
    panel.command(AppearanceCommand::Save);
    let draft = panel.draft().clone();
    assert_eq!(
        requests(&mut panel, &Ok(())),
        [EditorRequest::Save(draft.clone())]
    );
    assert_eq!(panel.unsaved(), 0);
    panel.observe(AppearanceState {
        appearance: draft.clone(),
        saved: draft,
        ..state()
    });
    assert_eq!(panel.unsaved(), 0);
    assert_eq!(panel.view().opacity.value, 80);

    // Nothing to save sends nothing.
    panel.command(AppearanceCommand::Save);
    assert_eq!(panel.next_request(), None);
}

#[test]
fn closing_always_releases_the_preview_and_discards_unsaved_changes() {
    let mut panel = panel();
    panel.open();
    assert_eq!(requests(&mut panel, &Ok(())), [EditorRequest::Refresh]);
    panel.close();
    assert_eq!(requests(&mut panel, &Ok(())), [EditorRequest::Revert]);

    panel.open();
    panel.command(AppearanceCommand::ChooseTheme(theme("Invented Tide")));
    panel.command(AppearanceCommand::ToggleList(AppearanceRow::Font));
    panel.close();
    assert_eq!(panel.draft(), &state().appearance);
    assert_eq!(panel.view().expanded, None);
    assert_eq!(
        requests(&mut panel, &Ok(())),
        [EditorRequest::Refresh, EditorRequest::Revert]
    );

    // A preview of a draft equal to the saved choices still ends.
    panel.observe(AppearanceState {
        preview: AppearancePreview::Editor,
        ..state()
    });
    panel.close();
    assert_eq!(requests(&mut panel, &Ok(())), [EditorRequest::Revert]);
}

#[test]
fn revert_drops_unsaved_changes_and_waiting_previews() {
    let mut panel = panel();
    panel.command(AppearanceCommand::SetAnimation(false));
    panel.preview_due(panel.revision());
    panel.command(AppearanceCommand::Revert);
    assert_eq!(panel.unsaved(), 0);
    assert!(panel.view().animation.value);
    panel.preview_due(panel.revision());
    assert_eq!(requests(&mut panel, &Ok(())), [EditorRequest::Revert]);
}

#[test]
fn another_editors_preview_holds_back_previews_and_shows_why_but_not_the_tab_title() {
    let mut panel = panel();
    panel.observe(AppearanceState {
        appearance: Appearance::default(),
        preview: AppearancePreview::OtherEditor,
        ..state()
    });
    assert_eq!(
        panel.view().notice,
        Some(PanelNotice::OtherEditorPreviewing)
    );
    // The picker's preview is not saved, so the saved choices stay.
    assert_eq!(panel.view().theme.value, "Invented Moss");
    panel.command(AppearanceCommand::Step {
        row: AppearanceRow::Size,
        forward: false,
    });
    panel.preview_due(panel.revision());
    panel.command(AppearanceCommand::SetTabTitle(
        TerminalTabTitleMode::NameAndTerminal,
    ));
    assert_eq!(
        panel.next_request(),
        Some(EditorRequest::TabTitle(
            TerminalTabTitleMode::NameAndTerminal
        ))
    );
    panel.finished(Ok(()));
    assert_eq!(panel.next_request(), None);

    panel.observe(state());
    let sent = requests(&mut panel, &Ok(()));
    assert!(matches!(sent[..], [EditorRequest::Preview(_)]));
}

#[test]
fn a_refused_request_shows_in_the_panel_until_one_succeeds() {
    let mut panel = panel();
    panel.command(AppearanceCommand::Save);
    panel.command(AppearanceCommand::ChooseFont(font("Fixture Code")));
    panel.command(AppearanceCommand::Save);
    requests(&mut panel, &Err("the desktop stopped".to_owned()));
    assert_eq!(
        panel.view().notice,
        Some(PanelNotice::Failed("the desktop stopped".to_owned()))
    );
    assert_eq!(panel.unsaved(), 1);
    panel.command(AppearanceCommand::Save);
    requests(&mut panel, &Ok(()));
    assert_eq!(panel.view().notice, None);
    assert_eq!(panel.unsaved(), 0);
}

#[test]
fn the_tab_title_applies_at_once_outside_the_draft_and_shows_the_asked_mode() {
    let mut panel = panel();
    panel.command(AppearanceCommand::SetTabTitle(
        TerminalTabTitleMode::Terminal,
    ));
    panel.command(AppearanceCommand::SetTabTitle(
        TerminalTabTitleMode::NameAndTerminal,
    ));
    assert_eq!(
        panel.view().tab_title,
        TerminalTabTitleMode::NameAndTerminal
    );
    assert_eq!(panel.unsaved(), 0);
    assert_eq!(
        requests(&mut panel, &Ok(())),
        [EditorRequest::TabTitle(
            TerminalTabTitleMode::NameAndTerminal
        )]
    );
    panel.observe(AppearanceState {
        tab_title_mode: TerminalTabTitleMode::NameAndTerminal,
        ..state()
    });
    assert_eq!(
        panel.view().tab_title,
        TerminalTabTitleMode::NameAndTerminal
    );

    panel.command(AppearanceCommand::SetTabTitle(TerminalTabTitleMode::Name));
    requests(&mut panel, &Err("the server refused".to_owned()));
    assert_eq!(
        panel.view().tab_title,
        TerminalTabTitleMode::NameAndTerminal
    );
}

#[test]
fn the_keyboard_walks_the_rows_and_the_stack_and_esc_collapses_before_closing() {
    let mut panel = panel();
    assert_eq!(panel.view().keyboard_row, None);
    for _ in 0..5 {
        panel.command(AppearanceCommand::Down);
    }
    assert_eq!(panel.view().keyboard_row, Some(AppearanceRow::Shaders));
    panel.command(AppearanceCommand::Down);
    assert_eq!(panel.view().keyboard_row, Some(AppearanceRow::Shader(0)));
    panel.command(AppearanceCommand::Reset);
    assert_eq!(stack(&panel), Vec::<String>::new());
    assert_eq!(panel.view().keyboard_row, Some(AppearanceRow::AddShader));
    for _ in 0..6 {
        panel.command(AppearanceCommand::Down);
    }
    assert_eq!(panel.view().keyboard_row, Some(AppearanceRow::TabTitle));
    panel.command(AppearanceCommand::Right);
    assert_eq!(panel.view().tab_title, TerminalTabTitleMode::Terminal);

    panel.command(AppearanceCommand::Up);
    assert_eq!(panel.view().keyboard_row, Some(AppearanceRow::ShaderFps));
    panel.command(AppearanceCommand::Right);
    assert_eq!(panel.view().shader_fps.value, ShaderFrameRate::CHOICES[2]);
    panel.command(AppearanceCommand::Reset);
    assert_eq!(panel.view().shader_fps.value, ShaderFrameRate::default());

    panel.command(AppearanceCommand::Up);
    panel.command(AppearanceCommand::Up);
    panel.command(AppearanceCommand::Activate);
    assert!(matches!(
        panel.view().expanded,
        Some(ExpandedView::Shaders(_))
    ));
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
    assert_eq!(panel.draft().font, Some(font("Invented Mono Light")));
    panel.command(AppearanceCommand::Up);
    assert_eq!(panel.draft().font, Some(font("Invented Mono")));
    panel.command(AppearanceCommand::Activate);
    assert_eq!(panel.view().expanded, None);

    // Collapsed, Left and Right step through every theme.
    panel.command(AppearanceCommand::Step {
        row: AppearanceRow::Theme,
        forward: true,
    });
    assert_eq!(panel.draft().theme, Some(theme("Invented Tide")));
    panel.command(AppearanceCommand::Step {
        row: AppearanceRow::Theme,
        forward: true,
    });
    assert_eq!(panel.draft().theme, Some(theme("Invented Dusk")));
}

#[test]
fn adding_shaders_follows_their_roles_and_marks_unsaved_additions() {
    let mut panel = panel();
    assert_eq!(stack(&panel), ["trail comet"]);
    panel.command(AppearanceCommand::AddShader(index(&panel, "scanlines")));
    panel.command(AppearanceCommand::AddShader(index(&panel, "film-grain")));
    assert_eq!(
        stack(&panel),
        ["trail comet", "overlay scanlines+", "overlay film-grain+"]
    );
    panel.command(AppearanceCommand::AddShader(index(&panel, "ink-smear")));
    assert_eq!(
        stack(&panel),
        [
            "trail ink-smear+",
            "overlay scanlines+",
            "overlay film-grain+"
        ]
    );
    panel.command(AppearanceCommand::AddShader(index(&panel, "scanlines")));
    assert_eq!(stack(&panel), ["trail ink-smear+", "overlay film-grain+"]);
    let view = panel.view();
    assert_eq!(view.shaders.inherited, "comet.glsl");
    assert!(view.shaders.marks.custom && view.shaders.marks.unsaved);
    let catalog = shader_catalog(&panel);
    let in_stack: Vec<(ShaderRole, Vec<(&str, bool)>)> = catalog
        .roles
        .iter()
        .map(|role| {
            (
                role.role,
                role.shaders
                    .iter()
                    .map(|shader| (shader.name.as_str(), shader.in_stack))
                    .collect(),
            )
        })
        .collect();
    assert_eq!(
        in_stack,
        [
            (
                ShaderRole::Trail,
                vec![("comet", false), ("ink-smear", true)]
            ),
            (
                ShaderRole::Overlay,
                vec![("scanlines", false), ("film-grain", true)]
            ),
            (ShaderRole::Cursor, vec![("pulse", false)]),
        ]
    );

    panel.command(AppearanceCommand::Inherit(AppearanceField::Shaders));
    assert_eq!(stack(&panel), ["trail comet"]);
    assert_eq!(panel.draft().shaders, None);
}

#[test]
fn a_highlighted_trail_or_cursor_shader_previews_in_its_roles_place_and_moves_the_cursor() {
    let mut panel = panel();
    panel.command(AppearanceCommand::ToggleList(AppearanceRow::AddShader));
    assert!(!panel.cursor_motion());
    let before = panel.revision();
    panel.command(AppearanceCommand::Down);
    panel.command(AppearanceCommand::Down);
    assert!(panel.cursor_motion());
    assert!(panel.revision() > before);
    assert_eq!(panel.draft().shaders, None);
    assert_eq!(
        panel.preview_appearance().shaders,
        Some(ShaderStack::try_new(vec![path("ink-smear")]).unwrap())
    );

    // An overlay previews nothing until it joins the stack.
    let before = panel.revision();
    panel.command(AppearanceCommand::Down);
    assert!(!panel.cursor_motion());
    assert_eq!(panel.revision(), before + 1);
    assert_eq!(panel.preview_appearance(), *panel.draft());
    panel.command(AppearanceCommand::Activate);
    assert_eq!(stack(&panel), ["trail comet", "overlay scanlines+"]);

    panel.command(AppearanceCommand::HighlightShader(index(&panel, "pulse")));
    assert!(panel.cursor_motion());
    panel.command(AppearanceCommand::Dismiss);
    assert!(!panel.cursor_motion());
    assert_eq!(panel.preview_appearance(), *panel.draft());
}

#[test]
fn shaders_outside_the_catalog_keep_running_after_the_catalogs() {
    let outside = ShaderPath::try_new(PathBuf::from("/elsewhere/vignette.glsl")).unwrap();
    let mut panel = AppearancePanel::new(AppearanceState {
        appearance: Appearance {
            shaders: Some(ShaderStack::try_new(vec![outside.clone(), path("comet")]).unwrap()),
            ..Appearance::default()
        },
        saved: Appearance {
            shaders: Some(ShaderStack::try_new(vec![outside.clone(), path("comet")]).unwrap()),
            ..Appearance::default()
        },
        ..state()
    });
    panel.set_choices(choices());
    assert_eq!(stack(&panel), ["? vignette", "trail comet"]);
    panel.command(AppearanceCommand::AddShader(index(&panel, "pulse")));
    assert_eq!(
        stack(&panel),
        ["trail comet", "cursor pulse+", "? vignette"]
    );
    panel.command(AppearanceCommand::RemoveShader(0));
    assert_eq!(
        panel.draft().shaders,
        Some(ShaderStack::try_new(vec![path("pulse"), outside]).unwrap())
    );
}

#[test]
fn a_saved_state_from_elsewhere_replaces_a_draft_without_unsaved_changes_only() {
    let mut panel = panel();
    let elsewhere = Appearance {
        font_size: Some(size(20)),
        ..Appearance::default()
    };
    panel.observe(AppearanceState {
        appearance: elsewhere.clone(),
        saved: elsewhere.clone(),
        ..state()
    });
    assert_eq!(panel.draft(), &elsewhere);

    panel.command(AppearanceCommand::ChooseFont(font("Fixture Code")));
    panel.observe(AppearanceState {
        appearance: Appearance::default(),
        saved: Appearance::default(),
        ..state()
    });
    assert_eq!(panel.draft().font, Some(font("Fixture Code")));
    assert_eq!(panel.draft().font_size, Some(size(20)));
    assert_eq!(panel.unsaved(), 2);
}

#[test]
fn opening_during_a_peer_preview_uses_the_persisted_choices_as_its_baseline() {
    let peer = AppearanceState {
        appearance: Appearance {
            font_size: Some(size(24)),
            ..Appearance::default()
        },
        preview: AppearancePreview::OtherEditor,
        ..state()
    };
    let mut panel = AppearancePanel::new(peer);
    assert_eq!(panel.draft(), &state().saved);
    assert_eq!(panel.unsaved(), 0);
    panel.command(AppearanceCommand::Step {
        row: AppearanceRow::Size,
        forward: true,
    });
    assert_eq!(panel.draft().font_size, Some(size(14)));
}

#[test]
fn a_save_finishing_after_close_or_revert_advances_the_discarded_draft() {
    for (close, observe_first) in [(false, false), (false, true), (true, false), (true, true)] {
        let mut panel = panel();
        panel.command(AppearanceCommand::ChooseFont(font("Fixture Code")));
        panel.command(AppearanceCommand::Save);
        let saved = panel.draft().clone();
        assert_eq!(
            panel.next_request(),
            Some(EditorRequest::Save(saved.clone()))
        );
        if close {
            panel.close();
        } else {
            panel.command(AppearanceCommand::Revert);
        }
        let published = AppearanceState {
            appearance: saved.clone(),
            saved: saved.clone(),
            ..state()
        };
        if observe_first {
            panel.observe(published.clone());
        }
        panel.finished(Ok(()));
        panel.observe(published);
        panel.open();
        assert_eq!(panel.draft(), &saved);
        assert_eq!(panel.unsaved(), 0);
    }
}

#[test]
fn a_save_finishing_after_discard_preserves_a_subsequent_edit() {
    let mut panel = panel();
    panel.command(AppearanceCommand::ChooseFont(font("Fixture Code")));
    panel.command(AppearanceCommand::Save);
    let saved = panel.draft().clone();
    assert_eq!(
        panel.next_request(),
        Some(EditorRequest::Save(saved.clone()))
    );
    panel.close();
    panel.open();
    panel.command(AppearanceCommand::ChooseFont(font("Invented Mono Light")));
    panel.finished(Ok(()));
    panel.observe(AppearanceState {
        appearance: saved.clone(),
        saved,
        ..state()
    });
    assert_eq!(panel.draft().font, Some(font("Invented Mono Light")));
    assert_eq!(panel.unsaved(), 1);
}

#[test]
fn closing_releases_a_temporary_shader_preview_before_its_answer_or_publication() {
    let mut panel = panel();
    panel.command(AppearanceCommand::ToggleList(AppearanceRow::AddShader));
    panel.command(AppearanceCommand::HighlightShader(index(
        &panel,
        "ink-smear",
    )));
    let revision = panel.revision();
    panel.preview_due(revision);
    let appearance = previewed(panel.next_request());
    assert_ne!(appearance, state().saved);
    assert_eq!(panel.draft(), &state().saved);
    panel.close();
    assert_eq!(panel.next_request(), None);
    panel.finished(Ok(()));
    panel.observe(AppearanceState {
        appearance,
        preview: AppearancePreview::Editor,
        ..state()
    });
    panel.preview_due(revision);
    assert_eq!(panel.next_request(), Some(EditorRequest::Revert));
    panel.finished(Ok(()));
    panel.observe(state());
    assert_eq!(panel.next_request(), None);
    assert_eq!(panel.draft(), &state().saved);
}

#[test]
fn a_closed_panels_preview_release_waits_for_a_peer_owner() {
    let mut panel = panel();
    panel.command(AppearanceCommand::ToggleList(AppearanceRow::AddShader));
    panel.command(AppearanceCommand::HighlightShader(index(
        &panel,
        "ink-smear",
    )));
    panel.preview_due(panel.revision());
    previewed(panel.next_request());
    panel.close();
    panel.finished(Err("another editor owns the preview".to_owned()));
    panel.observe(AppearanceState {
        preview: AppearancePreview::OtherEditor,
        ..state()
    });
    assert_eq!(panel.next_request(), None);
    panel.observe(state());
    assert_eq!(panel.next_request(), Some(EditorRequest::Revert));
}

#[test]
fn closing_releases_a_temporary_shader_after_its_reply_before_state_publication() {
    let mut panel = panel();
    panel.command(AppearanceCommand::ToggleList(AppearanceRow::AddShader));
    panel.command(AppearanceCommand::HighlightShader(index(
        &panel,
        "ink-smear",
    )));
    panel.preview_due(panel.revision());
    let appearance = previewed(panel.next_request());
    panel.finished(Ok(()));
    assert_eq!(panel.draft(), &state().saved);
    panel.close();
    panel.observe(AppearanceState {
        appearance,
        preview: AppearancePreview::Editor,
        ..state()
    });
    assert_eq!(panel.next_request(), Some(EditorRequest::Revert));
    panel.finished(Ok(()));
    panel.observe(state());
    assert_eq!(panel.next_request(), None);
    assert_eq!(panel.unsaved(), 0);
}
