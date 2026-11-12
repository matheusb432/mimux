#![allow(clippy::unwrap_used, reason = "unwrap can be used in test setup")]

use std::path::PathBuf;

use mimux_client::local_server::shader_catalog::ShaderCatalogLoad;
use mimux_models::{
    ghostty::{
        ShaderPath, ThemeSwatch,
        config::CustomShader,
        shader_catalog::{ShaderCatalogEntry, ShaderRole},
    },
    rgb_color::RgbColor,
};

use super::*;
use crate::appearance_choices::{ChoiceReadError, ThemeChoice};

/// Ghostty sets 13 points, the `Invented Dusk` theme, and runs `comet.glsl`; the saved choices
/// pick the `Invented Moss` theme.
fn state() -> AppearanceState {
    AppearanceState {
        saved: Appearance::uniform(WindowAppearance {
            theme: Some(theme("Invented Moss")),
            ..WindowAppearance::default()
        }),
        appearance: Appearance::uniform(WindowAppearance {
            theme: Some(theme("Invented Moss")),
            ..WindowAppearance::default()
        }),
        inherited: InheritedAppearance {
            font: Some(font("Invented Mono")),
            font_size_points: 13,
            theme: Some(theme("Invented Dusk")),
            padding_points: 8,
            opacity_percent: 100,
            shaders: vec![required(path("comet"))],
            animate: CustomShaderAnimation::Focused,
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

fn outside_path(name: &str) -> ShaderPath {
    ShaderPath::try_new(PathBuf::from(format!("/elsewhere/{name}.glsl"))).unwrap()
}

/// `path` as the Ghostty configuration lists it without `?`.
fn required(path: ShaderPath) -> CustomShader {
    CustomShader {
        path,
        optional: false,
    }
}

/// A panel over a Ghostty configuration that runs `shaders`, with no stack chosen.
fn panel_inheriting(shaders: Vec<CustomShader>) -> AppearancePanel {
    let mut panel = AppearancePanel::new(
        AppearanceState {
            inherited: InheritedAppearance {
                shaders,
                ..state().inherited
            },
            ..state()
        },
        DesktopWindow::Main,
    );
    panel.set_choices(choices());
    panel
}

fn main_stack(panel: &AppearancePanel) -> Option<Vec<ShaderPath>> {
    let stack = panel.draft().main.shaders.as_ref()?;
    Some(stack.paths().to_vec())
}

/// A trail pair, two overlays, and a cursor shader.
fn choices() -> AppearanceChoices {
    choices_cataloguing(&[
        ("comet", ShaderRole::Trail),
        ("ink-smear", ShaderRole::Trail),
        ("scanlines", ShaderRole::Overlay),
        ("film-grain", ShaderRole::Overlay),
        ("pulse", ShaderRole::Cursor),
    ])
}

/// The lists of [`choices`] with a catalog of `shaders`.
fn choices_cataloguing(shaders: &[(&str, ShaderRole)]) -> AppearanceChoices {
    let entries = shaders
        .iter()
        .map(|(name, role)| ShaderCatalogEntry {
            name: (*name).to_owned(),
            role: *role,
            description: format!("{name} described"),
            render_last: false,
        })
        .collect();
    let files: Vec<PathBuf> = shaders
        .iter()
        .map(|(name, _)| path(name).into_inner())
        .collect();
    let catalog = ShaderCatalog::from_entries(entries, &files).unwrap();
    let swatch = ThemeSwatch {
        background: RgbColor::from_rgb(0x10, 0x18, 0x20),
        foreground: RgbColor::from_rgb(0xe0, 0xe0, 0xe0),
        accents: [None; ThemeSwatch::ACCENTS_LEN],
    };
    AppearanceChoices {
        themes: Ok(["Invented Dusk", "Invented Moss", "Invented Tide"]
            .into_iter()
            .map(|name| ThemeChoice {
                theme: theme(name),
                swatch: swatch.clone(),
            })
            .collect()),
        fonts: Ok(["Fixture Code", "Invented Mono", "Invented Mono Light"]
            .into_iter()
            .map(font)
            .collect()),
        shaders: Ok(ShaderCatalogLoad {
            catalog,
            failure: None,
        }),
    }
}

fn panel() -> AppearancePanel {
    let mut panel = AppearancePanel::new(state(), DesktopWindow::Main);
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
    assert_eq!(preview.main.font_size, Some(size(15)));
    panel.command(AppearanceCommand::Step {
        row: AppearanceRow::Padding,
        forward: false,
    });
    panel.preview_due(panel.revision());
    assert_eq!(panel.next_request(), None);
    panel.finished(Ok(()));
    let preview = previewed(panel.next_request());
    assert_eq!(preview.main.padding, Some(Padding::try_new(7).unwrap()));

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
fn a_closed_panel_tries_a_failed_revert_again_a_few_times_while_it_stays_closed() {
    let busy: Result<(), String> = Err("appearance is busy; try again".to_owned());
    let mut panel = panel();
    panel.open();
    requests(&mut panel, &Ok(()));
    panel.close();
    let mut retries = 0;
    while panel.next_request() == Some(EditorRequest::Revert) {
        let Some(delay) = panel.finished(busy.clone()) else {
            break;
        };
        assert_eq!(delay, REVERT_RETRY_DELAY);
        retries += 1;
        panel.retry_revert();
    }
    assert_eq!(retries, REVERT_RETRIES_MAX);
    assert_eq!(panel.next_request(), None);

    // An open panel shows the failure instead, and a retry due once it opened asks nothing.
    panel.open();
    requests(&mut panel, &Ok(()));
    panel.command(AppearanceCommand::Revert);
    assert_eq!(panel.next_request(), Some(EditorRequest::Revert));
    assert_eq!(panel.finished(busy.clone()), None);
    assert_eq!(
        panel.view().notice,
        Some(PanelNotice::Failed(
            "appearance is busy; try again".to_owned()
        ))
    );
    panel.retry_revert();
    assert_eq!(panel.next_request(), None);

    // Each close counts its own failures, and a revert that goes through ends them.
    panel.close();
    assert_eq!(panel.next_request(), Some(EditorRequest::Revert));
    assert_eq!(panel.finished(busy), Some(REVERT_RETRY_DELAY));
    panel.retry_revert();
    assert_eq!(requests(&mut panel, &Ok(())), [EditorRequest::Revert]);
}

#[test]
fn animation_steps_through_ghosttys_three_modes_from_an_inherited_always() {
    let mut panel = AppearancePanel::new(
        AppearanceState {
            inherited: InheritedAppearance {
                animate: CustomShaderAnimation::Always,
                ..state().inherited
            },
            ..state()
        },
        DesktopWindow::Main,
    );
    assert_eq!(panel.view().animation.value, CustomShaderAnimation::Always);
    assert_eq!(panel.view().animation.inherited, "Always");
    let stepped: Vec<_> = (0..3)
        .map(|_| {
            panel.command(AppearanceCommand::Step {
                row: AppearanceRow::Animation,
                forward: true,
            });
            panel.view().animation.value
        })
        .collect();
    assert_eq!(
        stepped,
        [
            CustomShaderAnimation::Disabled,
            CustomShaderAnimation::Focused,
            CustomShaderAnimation::Always,
        ]
    );
    assert_eq!(
        panel.draft().main.animate,
        Some(CustomShaderAnimation::Always)
    );
}

#[test]
fn revert_drops_unsaved_changes_and_waiting_previews() {
    let mut panel = panel();
    panel.command(AppearanceCommand::SetAnimation(
        CustomShaderAnimation::Disabled,
    ));
    panel.preview_due(panel.revision());
    panel.command(AppearanceCommand::Revert);
    assert_eq!(panel.unsaved(), 0);
    assert_eq!(panel.view().animation.value, CustomShaderAnimation::Focused);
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
    panel.command(AppearanceCommand::Up);
    assert_eq!(panel.view().keyboard_row, Some(AppearanceRow::EditedWindow));
    panel.command(AppearanceCommand::Down);
    assert_eq!(panel.view().keyboard_row, Some(AppearanceRow::Shaders));
    panel.command(AppearanceCommand::Down);
    assert_eq!(panel.view().keyboard_row, Some(AppearanceRow::Shader(0)));
    panel.command(AppearanceCommand::Reset);
    assert_eq!(stack(&panel), Vec::<String>::new());
    assert_eq!(panel.view().keyboard_row, Some(AppearanceRow::AddShader));
    for _ in 0..8 {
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
    panel.command(AppearanceCommand::ToggleList(AppearanceRow::AddShader));
    let pulse = index(&panel, "pulse");
    panel.command(AppearanceCommand::HighlightShader(pulse));
    let revision = panel.revision();
    let roles = shader_catalog(&panel).roles;

    panel.set_choices(AppearanceChoices {
        shaders: Err(ChoiceReadError::Stopped),
        ..choices()
    });
    assert_eq!(index(&panel, "pulse"), pulse);
    assert_eq!(highlighted(&panel).as_deref(), Some("pulse"));
    assert_eq!(panel.revision(), revision);
    let catalog = shader_catalog(&panel);
    assert_eq!(catalog.roles, roles);
    assert_eq!(
        catalog.read_failure.as_deref(),
        Some(
            "Showing the shaders read earlier; reading them again failed: it stopped unexpectedly"
        )
    );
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
    assert_eq!(panel.draft().main.shaders, None);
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
    assert_eq!(panel.draft().main.shaders, None);
    assert_eq!(
        panel.preview_appearance().main.shaders,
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

/// The name of the shader the expanded catalog highlights.
fn highlighted(panel: &AppearancePanel) -> Option<String> {
    shader_catalog(panel)
        .roles
        .into_iter()
        .flat_map(|role| role.shaders)
        .find(|shader| shader.highlighted)
        .map(|shader| shader.name)
}

#[test]
fn a_reloaded_catalog_keeps_the_highlighted_shader_by_its_file_or_drops_the_highlight() {
    let mut panel = panel();
    panel.command(AppearanceCommand::ToggleList(AppearanceRow::AddShader));
    let stale = index(&panel, "pulse");
    panel.command(AppearanceCommand::HighlightShader(stale));
    let revision = panel.revision();

    // Without `ink-smear`, `pulse` moves to another index.
    panel.set_choices(choices_cataloguing(&[
        ("comet", ShaderRole::Trail),
        ("scanlines", ShaderRole::Overlay),
        ("film-grain", ShaderRole::Overlay),
        ("pulse", ShaderRole::Cursor),
    ]));
    assert_eq!(highlighted(&panel).as_deref(), Some("pulse"));
    assert_ne!(index(&panel, "pulse"), stale);
    assert!(panel.cursor_motion());
    assert_eq!(panel.revision(), revision);

    // A command built from the longer catalog names no shader of this one.
    panel.command(AppearanceCommand::AddShader(stale));
    panel.command(AppearanceCommand::HighlightShader(stale));
    assert_eq!(highlighted(&panel).as_deref(), Some("pulse"));
    assert_eq!(stack(&panel), ["trail comet"]);

    panel.set_choices(choices_cataloguing(&[("scanlines", ShaderRole::Overlay)]));
    assert_eq!(highlighted(&panel), None);
    assert!(!panel.cursor_motion());
    assert_eq!(panel.preview_appearance(), *panel.draft());
    assert_eq!(panel.revision(), revision + 1);
    panel.command(AppearanceCommand::Down);
    assert_eq!(highlighted(&panel).as_deref(), Some("scanlines"));
}

#[test]
fn a_cursor_shader_previewed_for_another_window_leaves_this_windows_cursor_still() {
    let mut panel = panel();
    panel.command(AppearanceCommand::SetEditedWindow(DesktopWindow::Quake));
    panel.command(AppearanceCommand::ToggleList(AppearanceRow::AddShader));
    panel.command(AppearanceCommand::HighlightShader(index(&panel, "pulse")));
    assert_eq!(
        panel.preview_appearance().quake.shaders,
        Some(ShaderStack::try_new(vec![path("comet"), path("pulse")]).unwrap())
    );
    assert!(!panel.cursor_motion());

    panel.command(AppearanceCommand::SetEditedWindow(DesktopWindow::Main));
    panel.command(AppearanceCommand::ToggleList(AppearanceRow::AddShader));
    panel.command(AppearanceCommand::HighlightShader(index(&panel, "pulse")));
    assert!(panel.cursor_motion());
}

#[test]
fn values_belong_to_the_window_the_window_row_selects_starting_with_the_panels_own() {
    let mut panel = AppearancePanel::new(state(), DesktopWindow::Quake);
    panel.set_choices(choices());
    assert_eq!(panel.view().edited_window.value, DesktopWindow::Quake);
    panel.command(AppearanceCommand::AddShader(index(&panel, "scanlines")));
    panel.command(AppearanceCommand::SetAnimation(
        CustomShaderAnimation::Disabled,
    ));
    assert_eq!(stack(&panel), ["trail comet", "overlay scanlines+"]);
    panel.command(AppearanceCommand::Step {
        row: AppearanceRow::Size,
        forward: false,
    });
    let quake = panel.draft().quake.clone();
    assert_eq!(quake.animate, Some(CustomShaderAnimation::Disabled));
    assert_eq!(
        quake.shaders,
        Some(ShaderStack::try_new(vec![path("comet"), path("scanlines")]).unwrap())
    );
    assert_eq!(quake.font_size, Some(size(12)));
    assert_eq!(panel.draft().main, state().saved.main);
    assert_eq!(panel.unsaved(), 3);

    // Moving to another window closes the catalog, so its highlight stops previewing there.
    panel.command(AppearanceCommand::HighlightShader(index(
        &panel,
        "ink-smear",
    )));
    panel.command(AppearanceCommand::Step {
        row: AppearanceRow::EditedWindow,
        forward: true,
    });
    let view = panel.view();
    assert_eq!(view.edited_window.value, DesktopWindow::Ask);
    assert_eq!(view.edited_window.unsaved, [DesktopWindow::Quake]);
    assert_eq!(view.expanded, None);
    assert!(!view.shaders.marks.custom && !view.animation.marks.custom);
    assert!(!view.size.marks.custom);
    assert_eq!(view.size.value, 13);
    assert_eq!(stack(&panel), ["trail comet"]);
    assert_eq!(panel.preview_appearance(), *panel.draft());

    panel.command(AppearanceCommand::SetShaderFps(ShaderFrameRate::Uncapped));
    assert_eq!(
        panel.draft().ask.shader_fps,
        Some(ShaderFrameRate::Uncapped)
    );
    assert_eq!(panel.unsaved(), 4);
    panel.command(AppearanceCommand::Inherit(AppearanceField::ShaderFps));
    assert_eq!(panel.draft().ask, state().saved.ask);
    assert_eq!(panel.draft().quake, quake);

    panel.command(AppearanceCommand::SetEditedWindow(DesktopWindow::Main));
    panel.command(AppearanceCommand::Step {
        row: AppearanceRow::EditedWindow,
        forward: false,
    });
    assert_eq!(panel.edited_window(), DesktopWindow::Ask);
}

#[test]
fn opening_edits_the_shown_windows_shaders_from_the_first_row_again() {
    let mut panel = AppearancePanel::new(state(), DesktopWindow::Quake);
    panel.set_choices(choices());
    panel.open();
    assert_eq!(panel.edited_window(), DesktopWindow::Quake);
    panel.command(AppearanceCommand::SetEditedWindow(DesktopWindow::Main));
    panel.command(AppearanceCommand::Down);
    assert_eq!(panel.view().keyboard_row, Some(AppearanceRow::Shaders));
    panel.close();

    panel.open();
    assert_eq!(panel.edited_window(), DesktopWindow::Quake);
    panel.command(AppearanceCommand::Up);
    assert_eq!(panel.view().keyboard_row, Some(AppearanceRow::EditedWindow));
}

#[test]
fn shaders_outside_the_catalog_keep_running_after_the_catalogs() {
    let outside = ShaderPath::try_new(PathBuf::from("/elsewhere/vignette.glsl")).unwrap();
    let mut appearance = Appearance::default();
    appearance.main.shaders =
        Some(ShaderStack::try_new(vec![outside.clone(), path("comet")]).unwrap());
    let mut panel = AppearancePanel::new(
        AppearanceState {
            appearance: appearance.clone(),
            saved: appearance,
            ..state()
        },
        DesktopWindow::Main,
    );
    panel.set_choices(choices());
    assert_eq!(stack(&panel), ["? vignette", "trail comet"]);
    panel.command(AppearanceCommand::AddShader(index(&panel, "pulse")));
    assert_eq!(
        stack(&panel),
        ["trail comet", "cursor pulse+", "? vignette"]
    );
    panel.command(AppearanceCommand::RemoveShader(0));
    assert_eq!(
        panel.draft().main.shaders,
        Some(ShaderStack::try_new(vec![path("pulse"), outside]).unwrap())
    );
}

#[test]
fn an_inherited_shader_outside_the_catalog_stays_in_a_stack_the_panel_changes() {
    let outside = outside_path("vignette");
    let mut panel = panel_inheriting(vec![required(outside.clone()), required(path("comet"))]);
    assert_eq!(stack(&panel), ["? vignette", "trail comet"]);
    panel.command(AppearanceCommand::AddShader(index(&panel, "scanlines")));
    assert_eq!(
        main_stack(&panel),
        Some(vec![path("comet"), path("scanlines"), outside])
    );
}

#[test]
fn an_optional_inherited_shader_outside_the_catalog_leaves_a_stack_the_panel_changes() {
    let optional = |path| CustomShader {
        path,
        optional: true,
    };
    let mut panel = panel_inheriting(vec![
        optional(outside_path("vignette")),
        optional(path("comet")),
        required(outside_path("bloom")),
    ]);
    assert_eq!(stack(&panel), ["? vignette", "trail comet", "? bloom"]);
    panel.command(AppearanceCommand::AddShader(index(&panel, "scanlines")));
    assert_eq!(
        main_stack(&panel),
        Some(vec![
            path("comet"),
            path("scanlines"),
            outside_path("bloom")
        ])
    );
}

#[test]
fn a_shader_the_configuration_lists_twice_runs_once_in_a_stack_the_panel_changes() {
    let twice = |path: ShaderPath| [required(path.clone()), required(path)];
    let inherited: Vec<_> = [
        twice(outside_path("vignette")),
        twice(path("scanlines")),
        twice(path("comet")),
    ]
    .concat();

    let mut added = panel_inheriting(inherited.clone());
    added.command(AppearanceCommand::AddShader(index(&added, "pulse")));
    assert_eq!(
        main_stack(&added),
        Some(vec![
            path("comet"),
            path("scanlines"),
            path("pulse"),
            outside_path("vignette"),
        ])
    );

    let mut removed = panel_inheriting(inherited);
    removed.command(AppearanceCommand::RemoveShader(5));
    assert_eq!(
        main_stack(&removed),
        Some(vec![
            outside_path("vignette"),
            path("scanlines"),
            path("comet")
        ])
    );
}

#[test]
fn inherited_shaders_outside_the_catalog_fill_what_room_the_catalogs_leave() {
    let outside: Vec<_> = (0..ShaderStack::LENGTH_MAX + 4)
        .map(|number| outside_path(&format!("invented-{number}")))
        .collect();
    let inherited = || outside.iter().cloned().map(required).collect();

    let mut added = panel_inheriting(inherited());
    added.command(AppearanceCommand::AddShader(index(&added, "comet")));
    let mut kept = vec![path("comet")];
    kept.extend_from_slice(&outside[..ShaderStack::LENGTH_MAX - 1]);
    assert_eq!(main_stack(&added), Some(kept));

    let mut removed = panel_inheriting(inherited());
    let last = outside.len() - 1;
    // From the Window row past the Stack row to the first shader.
    for _ in 0..2 {
        removed.command(AppearanceCommand::Down);
    }
    for _ in 0..last {
        removed.command(AppearanceCommand::Down);
    }
    assert_eq!(
        removed.view().keyboard_row,
        Some(AppearanceRow::Shader(last))
    );
    removed.command(AppearanceCommand::Reset);
    assert_eq!(
        main_stack(&removed),
        Some(outside[..ShaderStack::LENGTH_MAX].to_vec())
    );
    assert_eq!(
        removed.view().keyboard_row,
        Some(AppearanceRow::Shader(ShaderStack::LENGTH_MAX - 1))
    );
}

#[test]
fn a_saved_state_from_elsewhere_replaces_a_draft_without_unsaved_changes_only() {
    let mut panel = panel();
    let elsewhere = Appearance {
        main: WindowAppearance {
            font_size: Some(size(20)),
            ..WindowAppearance::default()
        },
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
    assert_eq!(panel.draft().main.font, Some(font("Fixture Code")));
    assert_eq!(panel.draft().main.font_size, Some(size(20)));
    assert_eq!(panel.unsaved(), 2);
}

#[test]
fn opening_during_a_peer_preview_uses_the_persisted_choices_as_its_baseline() {
    let peer = AppearanceState {
        appearance: Appearance::uniform(WindowAppearance {
            font_size: Some(size(24)),
            ..WindowAppearance::default()
        }),
        preview: AppearancePreview::OtherEditor,
        ..state()
    };
    let mut panel = AppearancePanel::new(peer, DesktopWindow::Main);
    assert_eq!(panel.draft(), &state().saved);
    assert_eq!(panel.unsaved(), 0);
    panel.command(AppearanceCommand::Step {
        row: AppearanceRow::Size,
        forward: true,
    });
    assert_eq!(panel.draft().main.font_size, Some(size(14)));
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
    assert_eq!(panel.draft().main.font, Some(font("Invented Mono Light")));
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
